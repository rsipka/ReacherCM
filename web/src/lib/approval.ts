// "Approve this device" from a trusted device, as a new phone does: the
// browser asks, both devices show a 6-digit code, the trusted device sends
// the vault identity sealed for this request. See
// src-tauri/src/ipc/sync_vault_enrollment.rs for the other side.

import { api, server } from './auth';
import * as store from './store';
import { reader, type ApprovalRequest } from './wasm';

export const TRANSFER = 'vault-identity';

interface Relay {
	id: string;
	commitment: string;
	senderKey: string;
	recipientKey: string;
	ciphertext: string;
}

/** What the trusted device sends, without the identity key. */
export interface Transfer {
	identity: {
		user_uuid: string;
		salt: string;
		public_key: string;
		encrypted_key: string;
		nonce: string;
		internal_vault_ids?: Record<string, string>;
	};
	organizations: { organization: string; vault: string; owner: string }[];
}

export class ApprovalError extends Error {
	constructor(readonly key: string) {
		super(key);
	}
}

async function send(action: string, id: string, value: string): Promise<Relay> {
	const response = await api(`/api/v1/vault-device-links/${action}`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
		body: new URLSearchParams({ id, value })
	});
	if (response.ok) return response.json();
	if (response.status === 410) throw new ApprovalError('sync_account.link_expired');
	if (response.status === 404) throw new ApprovalError('sync_account.link_server_upgrade');
	throw new ApprovalError('sync_account.link_failed');
}

async function username(): Promise<string> {
	const response = await api('/api/v1/me');
	if (!response.ok) throw new ApprovalError('sync_account.link_failed');
	return (await response.json()).username;
}

export interface Approval {
	/** Set once the trusted device has claimed the request. */
	code?: string;
	done: boolean;
}

/** One request, polled until the trusted device delivers. */
export class Request {
	private closed = false;

	private constructor(
		private readonly request: ApprovalRequest,
		readonly id: string,
		private readonly username: string,
		private peer = ''
	) {}

	static async start(): Promise<Request> {
		const { ApprovalRequest } = await reader();
		const request = new ApprovalRequest();
		const name = await username();
		const relay = await send('start', '', request.commitment());
		return new Request(request, relay.id, name);
	}

	async poll(): Promise<Approval> {
		const relay = await send('status', this.id, '');
		// Canceled while the server answered: the key is already gone.
		if (this.closed) return { done: false };
		if (relay.commitment !== this.request.commitment()) throw new ApprovalError('sync_account.link_failed');
		if (!relay.senderKey) return { done: false };
		if (this.peer && this.peer !== relay.senderKey) throw new ApprovalError('sync_account.link_failed');
		this.peer = relay.senderKey;
		const code = this.request.code(this.id, server(), this.username, relay.senderKey);
		if (!relay.recipientKey) {
			await send('reveal', this.id, this.request.publicKey());
			if (this.closed) return { done: false };
			return { code, done: false };
		}
		if (relay.recipientKey !== this.request.publicKey()) throw new ApprovalError('sync_account.link_failed');
		if (!relay.ciphertext) return { code, done: false };
		let transfer: string;
		try {
			transfer = this.request.open(this.id, server(), this.username, relay.senderKey, relay.ciphertext);
		} catch (error) {
			throw new ApprovalError(
				error instanceof Error && error.message === 'no_password' ? 'web.approval_no_password' : 'sync_account.link_failed'
			);
		}
		await store.put(TRANSFER, JSON.parse(transfer) as Transfer);
		await this.cancel();
		return { code, done: true };
	}

	/** End the request on the server and drop its one-time key. Safe to call twice. */
	async cancel(): Promise<void> {
		if (this.closed) return;
		this.closed = true;
		this.request.free();
		await send('cancel', this.id, '').catch(() => undefined);
	}
}
