/**
 * The QR code a device shows while it waits for vault access, and its
 * reading on the phone that approves it.
 *
 * Version 2 also names the Sync server and account the waiting device is
 * signed in to, so a phone signed in elsewhere can say so instead of
 * reporting the request as expired. Version 1 (only the request id) is
 * still read.
 */

const V1 = 'reachercm-vault-approve1:';
const V2 = 'reachercm-vault-approve2:';
const ID = /^[A-Za-z0-9_-]{43}$/;

export interface ApprovalAccount {
	server: string;
	username: string;
}

export interface ScannedApproval {
	id: string;
	/** Missing in a version 1 code. */
	account: ApprovalAccount | null;
}

export function approvalQr(id: string, account: ApprovalAccount | null): string {
	if (!account) return V1 + id;
	return `${V2}${id}?${new URLSearchParams({ s: account.server, u: account.username })}`;
}

export function parseApprovalQr(text: string): ScannedApproval | null {
	const value = text.trim();
	if (value.startsWith(V1)) {
		const id = value.slice(V1.length);
		return ID.test(id) ? { id, account: null } : null;
	}
	if (!value.startsWith(V2)) return null;
	const [id, query = ''] = value.slice(V2.length).split('?', 2);
	if (!ID.test(id)) return null;
	const params = new URLSearchParams(query);
	const server = params.get('s');
	const username = params.get('u');
	return { id, account: server && username ? { server, username } : null };
}

/** The same server origin (scheme, host, port) and username. */
export function sameSyncAccount(a: ApprovalAccount, b: ApprovalAccount): boolean {
	return origin(a.server) === origin(b.server) && a.username === b.username;
}

function origin(server: string): string {
	try {
		return new URL(server).origin.toLowerCase();
	} catch {
		return server.trim().replace(/\/+$/, '').toLowerCase();
	}
}
