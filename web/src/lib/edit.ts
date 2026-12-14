// Changes to a vault, written as the app's sync writes them: the bundle is
// read, the changed items are sealed into it in the browser (the vault
// reader's editVault), and it goes back only if nobody wrote it meanwhile
// (If-Match). If someone did, it is read again and the change applied to
// the newer copy, as the app does.

import { api } from './auth';
import type { WebIdentity } from './wasm';
import type { Folder, VaultView } from './vault';

/** One item to write; `data` null deletes it for good. */
export interface Change {
	id: string;
	name: string;
	category: string;
	data: string | null;
}

export class EditError extends Error {
	/** A translation key. */
	constructor(readonly key: string) {
		super(key);
	}
}

const DEVICE_KEY = 'reachercm-web-device';

/** Names this browser in the records it writes, as each app device does. */
function device(): string {
	let id = localStorage.getItem(DEVICE_KEY);
	if (!id) {
		id = `web-${crypto.randomUUID()}`;
		localStorage.setItem(DEVICE_KEY, id);
	}
	return id;
}

const ATTEMPTS = 4;

/** Write `changes` into `vault`. */
export async function write(identity: WebIdentity, vault: VaultView, changes: Change[]): Promise<void> {
	const source = vault.source;
	if (!source) throw new EditError('web.edit_unavailable');
	if (vault.readOnly) throw new EditError('web.edit_read_only');
	for (let attempt = 0; attempt < ATTEMPTS; attempt++) {
		const current = await api(source.path, { headers: { 'X-Reacher-Vault-History': '1' } });
		if (!current.ok) throw new EditError('web.edit_failed');
		const etag = current.headers.get('ETag');
		if (!etag) throw new EditError('web.edit_failed');
		const bundle = new Uint8Array(await current.arrayBuffer());
		let next: Uint8Array;
		try {
			const org = source.organization;
			next = org
				? identity.editOrganizationVault(bundle, org.id, vault.id, org.role, org.key_epoch, org.wrapped_key, org.owner, changes, device(), Date.now())
				: identity.editVault(bundle, changes, device(), Date.now());
		} catch (e) {
			const code = e instanceof Error ? e.message : String(e);
			throw new EditError(code === 'read_only' ? 'web.edit_read_only' : 'web.edit_failed');
		}
		const headers: Record<string, string> = {
			'Content-Type': 'application/octet-stream',
			'If-Match': etag,
			'X-Reacher-Vault-History': '1'
		};
		if (source.organization) headers['X-Reacher-Vault-Key-Epoch'] = String(source.organization.key_epoch);
		const put = await api(source.path, { method: 'PUT', headers, body: next as BodyInit });
		switch (put.status) {
			case 204:
				return;
			case 412:
				continue; // written meanwhile: once more on the newer copy
			case 403:
				throw new EditError('web.edit_read_only');
			case 409:
				throw new EditError('web.edit_rotation');
			case 423:
				throw new EditError('web.edit_restore_pending');
			case 413:
			case 507:
				throw new EditError('web.edit_too_big');
			default:
				throw new EditError('web.edit_failed');
		}
	}
	throw new EditError('web.edit_busy');
}

/** A new id, as the app makes them. */
export function newId(): string {
	return crypto.randomUUID();
}

/** A session saved under its record (`recordId`, the session id for a new one). */
export function sessionChange(session: Record<string, any>, recordId: string = session.id): Change {
	return { id: recordId, name: session.name ?? '', category: 'session', data: JSON.stringify(session) };
}

/** A folder saved: its record. */
export function folderChange(folder: Folder): Change {
	const raw = { ...(folder.raw ?? {}), id: folder.id, name: folder.name, parent_id: folder.parent_id ?? null };
	return { id: folder.recordId ?? folder.id, name: folder.name, category: 'folder', data: JSON.stringify(raw) };
}

/**
 * Into the Trash, as the app does it: the record stays (sealed like the
 * rest) with category `trash` and a mark of when and from which folder, so
 * every device lists it in its Trash for 30 days and can put it back.
 */
export function trashChange(session: Record<string, any>, recordId: string, folderPath: string): Change {
	const mark: Record<string, unknown> = { at: Math.floor(Date.now() / 1000) };
	if (folderPath) mark.folder_path = folderPath;
	return { id: recordId, name: session.name ?? '', category: 'trash', data: JSON.stringify({ ...session, trash: mark }) };
}

/** A folder deleted for good (only an empty one is offered). */
export function deleteChange(id: string): Change {
	return { id, name: '', category: '', data: null };
}
