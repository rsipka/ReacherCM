// Changes to a vault, written as the app's sync writes them: the bundle is
// read, the changed items are sealed into it in the browser (the vault
// reader's editVault), and it goes back only if nobody wrote it meanwhile
// (If-Match). If someone did, it is read again and the change applied to
// the newer copy, as the app does. Each change is put onto the copy that
// is there now field by field (lib/merge.ts), so saving one field never
// undoes another device's change to another field of the same record.

import { api } from './auth';
import type { WebIdentity } from './wasm';
import { fetchBundle, type Folder, type Opened, type VaultView } from './vault';
import { ConflictError, rebase, type Change, type RecordState } from './merge';

export type { Change } from './merge';

export class EditError extends Error {
	/** A translation key. `unclear`: the write was sent but no answer said
	 *  whether it was kept (no reply, or a server error from a proxy that
	 *  may have passed it on), so it may still have gone through. */
	constructor(
		readonly key: string,
		readonly unclear = false
	) {
		super(key);
	}
}

/** Whether a failed write may still have reached the vault. */
export function unclearWrite(e: unknown): boolean {
	return !(e instanceof EditError) || e.unclear;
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

/**
 * Write `changes` into `vault`. With `prepare`, the changes are worked out
 * again from each copy of the vault read for an attempt (the copy the
 * conditional write goes onto); nothing to change writes nothing.
 */
export async function write(
	identity: WebIdentity,
	vault: VaultView,
	changes: Change[],
	prepare?: (now: Map<string, RecordState>) => Change[]
): Promise<Uint8Array> {
	const source = vault.source;
	if (!source) throw new EditError('web.edit_unavailable');
	if (vault.readOnly) throw new EditError('web.edit_read_only');
	for (let attempt = 0; attempt < ATTEMPTS; attempt++) {
		const current = await fetchBundle(source.path);
		if (!current.ok) throw new EditError('web.edit_failed');
		const etag = current.headers.get('ETag');
		if (!etag) throw new EditError('web.edit_failed');
		const bundle = new Uint8Array(await current.arrayBuffer());
		let next: Uint8Array;
		try {
			const org = source.organization;
			const opened = (
				org
					? identity.openOrganizationVault(bundle, org.id, vault.id, org.role, org.key_epoch, org.wrapped_key, org.owner)
					: identity.openVault(bundle)
			) as Opened;
			const now = new Map<string, RecordState>(opened.items.map((i) => [i.id, { category: i.category, data: i.data }]));
			if (prepare) {
				changes = prepare(now);
				if (!changes.length) return bundle;
			}
			const rebased = vault.records ? rebase(changes, vault.records, now) : changes;
			next = org
				? identity.editOrganizationVault(bundle, org.id, vault.id, org.role, org.key_epoch, org.wrapped_key, org.owner, rebased, device(), Date.now())
				: identity.editVault(bundle, rebased, device(), Date.now());
		} catch (e) {
			if (e instanceof ConflictError) throw new EditError('web.edit_conflict');
			const code = e instanceof Error ? e.message : String(e);
			throw new EditError(code === 'read_only' ? 'web.edit_read_only' : 'web.edit_failed');
		}
		const headers: Record<string, string> = {
			'Content-Type': 'application/octet-stream',
			'If-Match': etag,
			'X-Reacher-Vault-History': '1'
		};
		if (source.organization) headers['X-Reacher-Vault-Key-Epoch'] = String(source.organization.key_epoch);
		let put: Response;
		try {
			put = await api(source.path, { method: 'PUT', headers, body: next as BodyInit });
		} catch {
			throw new EditError('web.edit_failed', true); // sent, no reply
		}
		switch (put.status) {
			case 204:
				return next;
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
				// A server error may come from a proxy after Sync kept it.
				throw new EditError('web.edit_failed', put.status >= 500);
		}
	}
	throw new EditError('web.edit_busy');
}

/**
 * The records `vault` holds on the server now, read afresh (not the page's
 * copy). Throws EditError when they can't be read.
 */
export async function readRecords(identity: WebIdentity, vault: VaultView): Promise<Map<string, RecordState>> {
	const source = vault.source;
	if (!source) throw new EditError('web.edit_unavailable');
	const current = await fetchBundle(source.path, { cache: 'no-store' });
	if (!current.ok) throw new EditError('web.edit_failed');
	const bundle = new Uint8Array(await current.arrayBuffer());
	try {
		const org = source.organization;
		const opened = (
			org
				? identity.openOrganizationVault(bundle, org.id, vault.id, org.role, org.key_epoch, org.wrapped_key, org.owner)
				: identity.openVault(bundle)
		) as Opened;
		return new Map(opened.items.map((i) => [i.id, { category: i.category, data: i.data }]));
	} catch {
		throw new EditError('web.edit_failed');
	}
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

export { withPassword } from './login.ts';

/** A saved credential written under its record. */
export function credentialChange(credential: Record<string, any>, recordId: string = credential.id): Change {
	return { id: recordId, name: credential.name ?? '', category: 'credential', data: JSON.stringify(credential) };
}

/**
 * Out of the Trash, as the app restores: the record is a session again,
 * without the mark, in `folderId` (null: no folder); its place in another
 * folder means nothing, so a moved one loses it.
 */
export function restoreChange(raw: Record<string, any>, recordId: string, folderId: string | null): Change {
	const out = { ...raw };
	delete out.trash;
	if ((out.folder_id ?? null) !== folderId) delete out.order;
	out.folder_id = folderId;
	return { id: recordId, name: out.name ?? '', category: 'session', data: JSON.stringify(out) };
}

/** A vault's tag looks, in the one record the app keeps them in. */
export function tagStylesChange(vault: VaultView, styles: { name: string; shape: string; color?: string | null }[]): Change {
	const raw = { ...(vault.tagStylesRecord?.raw ?? {}), styles: styles.map((s) => (s.color ? s : { name: s.name, shape: s.shape })) };
	return { id: vault.tagStylesRecord?.recordId ?? 'tag-styles', name: 'tag-styles', category: 'custom:tag_styles', data: JSON.stringify(raw) };
}

/**
 * A credential deleted, as the app does it: the sessions, folders and
 * Trash entries of its vault that log in with it stop naming it and go
 * back to their own login.
 */
export function deleteCredentialChanges(vault: VaultView, id: string): Change[] {
	const changes: Change[] = [];
	const unlink = (raw: Record<string, any> | undefined) => {
		if (!raw || raw.credential_id !== id) return null;
		const out = { ...raw };
		delete out.credential_id;
		return out;
	};
	for (const s of vault.sessions) {
		const out = unlink(s.raw);
		if (out) changes.push(sessionChange(out, s.recordId));
	}
	for (const f of vault.folders) {
		const out = unlink(f.raw);
		if (out) changes.push({ id: f.recordId ?? f.id, name: f.name, category: 'folder', data: JSON.stringify(out) });
	}
	for (const x of vault.trash ?? []) {
		const out = unlink(x.raw);
		if (out) changes.push({ id: x.recordId, name: x.name, category: 'trash', data: JSON.stringify(out) });
	}
	changes.push(deleteChange(vault.credentialRecords?.get(id) ?? id));
	return changes;
}

/** The reader's own login for a session or folder that asks each person
 *  for theirs: one of their own credentials, '@default', or null (none). */
export interface MyLogin {
	target: string;
	credentialId: string | null;
}

/**
 * The reader's own login for a session or folder that asks each person for
 * theirs, as the app files it in their personal vault: one of their own
 * saved credentials or "@default" (My default key); null forgets it, so the
 * next connect asks again.
 */
export function personalLoginChange(target: string, credentialId: string | null): Change {
	const id = `personal-login:${target}`;
	if (!credentialId) return deleteChange(id);
	return { id, name: id, category: 'custom:personal_login', data: JSON.stringify({ target, credential_id: credentialId }) };
}

/**
 * `vault` as if one field of a record had been saved without the rest:
 * after a change written on its own while an editor stays open (Clear
 * history), the editor's later save starts from this, so the merge sees
 * only its own changes and not a clash with that one.
 */
export function baseWithout<T extends { records?: Map<string, { category: string; data: string | null }> }>(vault: T, recordId: string, field: string): T {
	const before = vault.records?.get(recordId);
	if (!before?.data) return vault;
	try {
		const data = JSON.parse(before.data);
		delete data[field];
		const records = new Map(vault.records);
		records.set(recordId, { category: before.category, data: JSON.stringify(data) });
		return { ...vault, records };
	} catch {
		return vault;
	}
}
