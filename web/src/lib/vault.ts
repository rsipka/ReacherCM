// The account's vaults, opened in the browser with the identity the master
// password unlocks. Read-only: nothing is written back.

import { api } from './auth';
import type { Transfer } from './approval';
import { reader, readerError, type WebIdentity } from './wasm';

export interface Item {
	id: string;
	name: string;
	category: string;
	created_at: number;
	updated_at: number;
	data: string | null;
}

export interface Opened {
	info: { id: string; name: string; owner: string; vault_type: string };
	items: Item[];
}

export interface Session {
	id: string;
	name: string;
	kind: string;
	host: string;
	port: number;
	username: string;
	folder: string;
	tags: string[];
	/** The whole saved session, for connecting. Kept only while unlocked. */
	raw: Record<string, any>;
}

export interface VaultView {
	id: string;
	name: string;
	organization?: string;
	sessions: Session[];
	/** Saved credentials by id, for sessions that log in with one. */
	credentials: Map<string, Record<string, any>>;
	/** Translation key when the vault did not open. */
	error?: string;
}

export async function unlock(transfer: Transfer, password: string): Promise<WebIdentity> {
	const { WebIdentity } = await reader();
	const id = transfer.identity;
	return WebIdentity.unlock(id.user_uuid, id.salt, id.encrypted_key, id.nonce, id.public_key, password);
}

async function bundle(path: string): Promise<Uint8Array | null> {
	const response = await api(path);
	if (response.status === 404) return null;
	if (!response.ok) throw new Error('web.vault_download_failed');
	return new Uint8Array(await response.arrayBuffer());
}

function sessions(opened: Opened): Session[] {
	const folders = new Map<string, string>();
	for (const item of opened.items) {
		if (item.category !== 'folder' || !item.data) continue;
		try {
			const folder = JSON.parse(item.data);
			if (folder?.id && folder?.name) folders.set(folder.id, folder.name);
		} catch {
			/* not a folder record */
		}
	}
	const out: Session[] = [];
	for (const item of opened.items) {
		if (item.category !== 'session' || !item.data) continue;
		try {
			const s = JSON.parse(item.data);
			out.push({
				id: s.id ?? item.id,
				name: s.name ?? item.name,
				kind: s.kind ?? 'ssh',
				host: s.host ?? '',
				port: s.port ?? 0,
				username: s.username ?? '',
				folder: (s.folder_id && folders.get(s.folder_id)) ?? '',
				tags: Array.isArray(s.tags) ? s.tags : [],
				raw: s
			});
		} catch {
			/* skip a damaged record */
		}
	}
	return out.sort((a, b) => a.folder.localeCompare(b.folder) || a.name.localeCompare(b.name));
}

function credentials(opened: Opened): Map<string, Record<string, any>> {
	const out = new Map<string, Record<string, any>>();
	for (const item of opened.items) {
		if (item.category !== 'credential' || !item.data) continue;
		try {
			const c = JSON.parse(item.data);
			if (c?.id) out.set(c.id, c);
		} catch {
			/* skip a damaged record */
		}
	}
	return out;
}

function failure(error: unknown): string {
	const code = readerError(error);
	if (code.startsWith('web.')) return code;
	return code === 'untrusted_key' ? 'web.vault_untrusted' : code === 'newer_format' ? 'web.vault_newer' : 'web.vault_failed';
}

/** Every vault this identity can open: the personal one and organization vaults. */
export async function load(identity: WebIdentity, transfer: Transfer): Promise<VaultView[]> {
	const views: VaultView[] = [];
	const personal = transfer.identity.internal_vault_ids?.__personal__;
	if (personal) {
		try {
			const data = await bundle(`/api/v1/vaults/${encodeURIComponent(personal)}/bundle`);
			if (data) {
				const opened = identity.openVault(data) as Opened;
				views.push({ id: personal, name: opened.info.name, sessions: sessions(opened), credentials: credentials(opened) });
			}
		} catch (error) {
			views.push({ id: personal, name: '', sessions: [], credentials: new Map(), error: failure(error) });
		}
	}
	const organizations = await api('/api/v1/organizations');
	if (!organizations.ok) return views;
	for (const org of (await organizations.json()) as { id: string; name: string }[]) {
		const list = await api(`/api/v1/organizations/${org.id}/vaults`);
		if (!list.ok) continue;
		for (const access of (await list.json()) as {
			id: string;
			role: string;
			key_epoch: number;
			wrapped_key?: string;
		}[]) {
			const trusted = transfer.organizations.find(
				(o) => o.organization.toLowerCase() === org.id.toLowerCase() && o.vault.toLowerCase() === access.id.toLowerCase()
			);
			const view: VaultView = { id: access.id, name: '', organization: org.name, sessions: [], credentials: new Map() };
			views.push(view);
			if (!trusted) {
				view.error = 'web.vault_not_approved';
				continue;
			}
			try {
				const data = await bundle(`/api/v1/organizations/${org.id}/vaults/${access.id}/bundle`);
				if (!data) continue;
				const opened = identity.openOrganizationVault(
					data,
					org.id,
					access.id,
					access.role,
					access.key_epoch,
					access.wrapped_key,
					trusted.owner
				) as Opened;
				view.name = opened.info.name;
				view.sessions = sessions(opened);
				view.credentials = credentials(opened);
			} catch (error) {
				view.error = failure(error);
			}
		}
	}
	return views;
}
