// Changes to many items at once, as the desktop app makes them: moving
// sessions into a folder or their place in it (drag and drop), editing
// several sessions in one go, moving sessions to another vault, and the
// Credentials list's folders. Each function only builds the vault records
// to write (lib/edit.ts writes them); none reads or writes anything, so the
// rules are tested in Node (scripts/web-bulk-test.mjs).

import type { Change } from './edit';
import { withPassword } from './login.ts';

/** `credential_id` for "the session's own login, even in a folder that names a credential". */
export const OWN = 'own';
/** `credential_id` for "each person's own login" (shared vaults). */
export const PERSONAL = 'personal';

export interface FolderLike {
	id: string;
	recordId?: string;
	name: string;
	parent_id: string | null;
	raw?: Record<string, any>;
}

export interface SessionLike {
	id: string;
	recordId: string;
	name: string;
	folderId: string | null;
	tags: string[];
	raw: Record<string, any>;
}

export interface VaultLike {
	id: string;
	personal?: boolean;
	folders: FolderLike[];
	sessions: SessionLike[];
	credentials: Map<string, Record<string, any>>;
	credentialRecords?: Map<string, string>;
	tagStyles: { name: string; shape: string; color?: string | null }[];
	tagStylesRecord?: { recordId: string; raw: Record<string, any> };
	credentialFolders?: { id: string; recordId: string; name: string; parent_id: string | null; raw: Record<string, any> }[];
	/** Every record as read, by record id. */
	records?: Map<string, { category: string; data: string | null }>;
}

/** A copy of a record (plain JSON; the page's state proxies can't be structured-cloned). */
function clone<T>(value: T): T {
	return value === undefined ? value : JSON.parse(JSON.stringify(value));
}

export function sessionChange(raw: Record<string, any>, recordId: string): Change {
	return { id: recordId, name: raw.name ?? '', category: 'session', data: JSON.stringify(raw) };
}

function credentialChange(raw: Record<string, any>, recordId: string): Change {
	return { id: recordId, name: raw.name ?? '', category: 'credential', data: JSON.stringify(raw) };
}

function deleted(id: string): Change {
	return { id, name: '', category: '', data: null };
}

/** A shared vault's items name their vault; the personal vault's do not. */
function markVault(raw: Record<string, any>, vault: Pick<VaultLike, 'id' | 'personal'>): void {
	if (vault.personal) delete raw.vault_id;
	else raw.vault_id = vault.id;
}

// ---- Logins ----

/**
 * The credential a session logs in with and the folder it comes from (null:
 * the session names it), as the app works it out: its own `credential_id`,
 * else the nearest folder's. `own` means none.
 */
export function credentialOf(raw: Record<string, any>, folders: FolderLike[]): { id: string; folder: string | null } | null {
	const own = typeof raw.credential_id === 'string' ? raw.credential_id : '';
	if (own) return own === OWN ? null : { id: own, folder: null };
	return folderCredential(typeof raw.folder_id === 'string' ? raw.folder_id : null, folders);
}

/** The credential the nearest folder (from `folderId` up) names. */
export function folderCredential(folderId: string | null, folders: FolderLike[]): { id: string; folder: string } | null {
	const byId = new Map(folders.map((f) => [f.id, f]));
	const seen = new Set<string>();
	let current = folderId;
	while (current && !seen.has(current)) {
		seen.add(current);
		const f = byId.get(current);
		if (!f) return null;
		const linked = f.raw?.credential_id;
		if (typeof linked === 'string' && linked) return { id: linked, folder: f.id };
		current = f.parent_id;
	}
	return null;
}

// ---- Editing several sessions ----

export type BulkField = 'credential' | 'username' | 'password' | 'port' | 'domain' | 'tags' | 'notes' | 'favorite' | 'tab_color';

export interface BulkPatch {
	/** null: the folder's credential, or the session's own login; else 'own', 'personal' or a credential id. */
	credential?: string | null;
	username?: string;
	/** A new password (the old one goes into the history); null clears it. */
	password?: string | null;
	port?: number;
	/** RDP only; null or empty clears it. */
	domain?: string | null;
	tagsAdd?: string[];
	tagsRemove?: string[];
	notes?: { mode: 'clear' } | { mode: 'replace' | 'append'; text: string };
	favorite?: boolean;
	/** A colour name, 'none', or null to follow the folder. */
	tabColor?: string | null;
}

const NO_LOGIN = new Set(['wsl', 'serial']);
const CREDENTIAL_KINDS = new Set(['ssh', 'rdp', 'telnet', 'winbox', 'web', 'bmc', 'proxmox', 'mqtt', 's3']);

function kindOf(raw: Record<string, any>): string {
	return typeof raw.kind === 'string' ? raw.kind : 'ssh';
}

export function takesCredential(raw: Record<string, any>): boolean {
	return CREDENTIAL_KINDS.has(kindOf(raw));
}

/** Whether a saved credential (or each person's own) fills in the login,
 *  once the patch's credential choice (if any) is made. */
export function loginFromCredential(raw: Record<string, any>, folders: FolderLike[], credential?: string | null): boolean {
	if (!takesCredential(raw)) return false;
	if (credential === undefined) return credentialOf(raw, folders) !== null;
	if (credential === null) return folderCredential(typeof raw.folder_id === 'string' ? raw.folder_id : null, folders) !== null;
	return credential !== OWN;
}

/** Whether `field` can change on a session (the app's rules). */
export function appliesTo(field: BulkField, raw: Record<string, any>, folders: FolderLike[], credential?: string | null): boolean {
	const kind = kindOf(raw);
	const login = !NO_LOGIN.has(kind);
	switch (field) {
		case 'credential':
			return takesCredential(raw);
		case 'username':
			return login && !loginFromCredential(raw, folders, credential);
		case 'password':
			return login && (raw.auth_method?.type ?? 'Password') === 'Password' && !loginFromCredential(raw, folders, credential);
		case 'port':
			return login;
		case 'domain':
			return kind === 'rdp';
		default:
			return true;
	}
}

/** The fields a patch changes, in the editor's order. */
export function changedFields(p: BulkPatch): BulkField[] {
	const out: BulkField[] = [];
	if (p.credential !== undefined) out.push('credential');
	if (p.username !== undefined) out.push('username');
	if (p.password !== undefined) out.push('password');
	if (p.port !== undefined) out.push('port');
	if (p.domain !== undefined) out.push('domain');
	if (p.tagsAdd?.length || p.tagsRemove?.length) out.push('tags');
	if (p.notes !== undefined) out.push('notes');
	if (p.favorite !== undefined) out.push('favorite');
	if (p.tabColor !== undefined) out.push('tab_color');
	return out;
}

/** Tags typed as "a, b c". */
export function parseTags(text: string): string[] {
	return [...new Set(text.split(/[,\s]+/).map((x) => x.trim()).filter(Boolean))];
}

/**
 * One session with the patch made, as the app's bulk edit makes it: a field
 * the session does not take is left alone (and named in `skipped`).
 * `changed` is false when nothing differs, so nothing needs writing.
 */
export function applyPatch(
	raw: Record<string, any>,
	patch: BulkPatch,
	folders: FolderLike[],
	personalAllowed = true
): { out: Record<string, any>; changed: boolean; skipped: BulkField[] } {
	let out: Record<string, any> = clone(raw);
	const skipped: BulkField[] = [];
	if (patch.credential !== undefined) {
		if (!takesCredential(raw) || (patch.credential === PERSONAL && !personalAllowed)) skipped.push('credential');
		else if (patch.credential === null) delete out.credential_id;
		else out.credential_id = patch.credential;
	}
	const credential = skipped.includes('credential') ? undefined : patch.credential;
	if (patch.username !== undefined) {
		if (appliesTo('username', raw, folders, credential)) out.username = patch.username.trim();
		else skipped.push('username');
	}
	if (patch.password !== undefined) {
		if (appliesTo('password', raw, folders, credential)) {
			if (patch.password === null) {
				out.auth_method = { type: 'Password' };
			} else {
				out = withPassword(out, patch.password, false, true);
			}
		} else skipped.push('password');
	}
	if (patch.port !== undefined) {
		if (appliesTo('port', raw, folders)) out.port = patch.port;
		else skipped.push('port');
	}
	if (patch.domain !== undefined) {
		if (appliesTo('domain', raw, folders)) {
			const d = (patch.domain ?? '').trim();
			if (d) out.domain = d;
			else delete out.domain;
		} else skipped.push('domain');
	}
	if (patch.tagsAdd?.length || patch.tagsRemove?.length) {
		// Without regard to case; removed first, so a rename that only
		// changes case keeps the tag.
		let tags: string[] = Array.isArray(out.tags) ? [...out.tags] : [];
		const remove = (patch.tagsRemove ?? []).map((r) => r.trim().toLowerCase());
		tags = tags.filter((x) => !remove.includes(x.toLowerCase()));
		for (const tag of (patch.tagsAdd ?? []).map((x) => x.trim()).filter(Boolean)) {
			if (!tags.some((x) => x.toLowerCase() === tag.toLowerCase())) tags.push(tag);
		}
		out.tags = tags;
	}
	if (patch.notes) {
		if (patch.notes.mode === 'clear') delete out.notes;
		else if (patch.notes.mode === 'replace') out.notes = patch.notes.text;
		else {
			const before = typeof out.notes === 'string' ? out.notes.trimEnd() : '';
			out.notes = before ? `${before}\n${patch.notes.text}` : patch.notes.text;
		}
	}
	if (patch.favorite !== undefined) {
		if (patch.favorite) out.favorite = true;
		else delete out.favorite;
	}
	if (patch.tabColor !== undefined) {
		if (patch.tabColor) out.tab_color = patch.tabColor;
		else delete out.tab_color;
	}
	return { out, changed: JSON.stringify(out) !== JSON.stringify(raw), skipped };
}

// ---- Folders and order (drag and drop, Move to) ----

/** Sessions into a folder of their vault (null: none). The place they had
 *  in the old folder means nothing there, so it goes. */
export function moveToFolder(sessions: SessionLike[], folderId: string | null): Change[] {
	const out: Change[] = [];
	for (const s of sessions) {
		if ((s.folderId ?? null) === folderId) continue;
		const raw = clone(s.raw);
		raw.folder_id = folderId;
		delete raw.order;
		out.push(sessionChange(raw, s.recordId));
	}
	return out;
}

/** `ids` with `moving` taken out and put back at `index` of the original list. */
export function placeAt(ids: string[], moving: string[], index: number): string[] {
	const before = ids.slice(0, index).filter((id) => !moving.includes(id));
	const after = ids.slice(index).filter((id) => !moving.includes(id));
	return [...before, ...moving, ...after];
}

/** The folder's sessions in this order: each gets its place (`order`), in
 *  `folderId` (moved there when it came from another folder). */
export function orderChanges(sessions: SessionLike[], ids: string[], folderId: string | null): Change[] {
	const byId = new Map(sessions.map((s) => [s.id, s]));
	const out: Change[] = [];
	ids.forEach((id, index) => {
		const s = byId.get(id);
		if (!s) return;
		if (s.raw.order === index && (s.folderId ?? null) === folderId) return;
		const raw = clone(s.raw);
		raw.order = index;
		raw.folder_id = folderId;
		out.push(sessionChange(raw, s.recordId));
	});
	return out;
}

/** Whether a folder may go under `parentId` (null: the top): not into itself or one inside it. */
export function canMoveFolder(folders: { id: string; parent_id: string | null }[], folderId: string, parentId: string | null): boolean {
	if (!parentId) return true;
	const byId = new Map(folders.map((f) => [f.id, f]));
	if (!byId.has(parentId)) return false;
	const seen = new Set<string>();
	let current: string | null = parentId;
	while (current && !seen.has(current)) {
		if (current === folderId) return false;
		seen.add(current);
		current = byId.get(current)?.parent_id ?? null;
	}
	return true;
}

/** A session folder under another (null: the top). */
export function folderMoveChange(folder: FolderLike, parentId: string | null): Change {
	const raw = { ...(clone(folder.raw) ?? {}), id: folder.id, name: folder.name, parent_id: parentId };
	return { id: folder.recordId ?? folder.id, name: folder.name, category: 'folder', data: JSON.stringify(raw) };
}

// ---- Moving sessions to another vault ----

export interface VaultMovePlan {
	/** Written into the target vault first: the sessions, copied credentials, tag looks. */
	target: Change[];
	/** Then each source vault: its sessions removed. */
	sources: Map<string, Change[]>;
	/** What each source vault's sessions put into the target, to take out
	 *  again if they could not leave their old vault. */
	groups: Map<string, VaultMoveGroup>;
	moved: number;
	skipped: number;
	/** Not moved: the target already holds a record under the session's id. */
	taken: number;
	copied: number;
	unlinked: number;
}

/**
 * Sessions moved into `target` (into `folderId` there or none), as the app
 * moves them: each record goes as stored (host keys, notes, password
 * history and all), under the same id, and leaves its old vault (not to the
 * Trash, it lives on). A saved credential it uses (its own link, a jump
 * host's, or its old folder's when the new folder names none) is copied
 * into the target vault (an equal one there is reused), or with `copy` off
 * the link goes and it keeps its own login, with the credential's user name
 * if it had none. The target gets the tag looks it lacks. Its place in the
 * old folder goes.
 */
export function planVaultMove(items: { vault: VaultLike; session: SessionLike }[], target: VaultLike, folderId: string | null, copy: boolean): VaultMovePlan {
	const plan: VaultMovePlan = { target: [], sources: new Map(), groups: new Map(), moved: 0, skipped: 0, taken: 0, copied: 0, unlinked: 0 };
	// Ids the target already uses: a moved session written there would
	// overwrite that record (the save would take it for an edit).
	const used = new Set<string>();
	for (const [id, r] of target.records ?? []) if (r.data != null) used.add(id);
	for (const s of target.sessions) {
		used.add(s.id);
		used.add(s.recordId);
	}
	// Credentials in the target, with the copies made here.
	const there = new Map(target.credentials);
	const looks = [...target.tagStyles];
	let looksAdded = false;
	const auth = (c: Record<string, any>) => JSON.stringify(c.auth_method ?? null);

	for (const { vault, session } of items) {
		if (vault.id === target.id) {
			plan.skipped++;
			continue;
		}
		const recordId = String(session.raw?.id ?? session.id);
		if (used.has(recordId)) {
			plan.taken++;
			continue;
		}
		used.add(recordId);
		const group = plan.groups.get(vault.id) ?? { sessions: [], created: [], uses: new Set<string>() };
		plan.groups.set(vault.id, group);
		const obj: Record<string, any> = clone(session.raw);
		const carry = (record: Record<string, any>, id: string) => {
			if (there.has(id)) {
				record.credential_id = id;
				group.uses.add(id);
				return;
			}
			const found = vault.credentials.get(id);
			if (found && copy) {
				const same = [...there.values()].find(
					(c) => c.name === found.name && c.username === found.username && (c.domain ?? null) === (found.domain ?? null) && auth(c) === auth(found)
				);
				if (same) {
					record.credential_id = same.id;
					group.uses.add(same.id);
					return;
				}
				const made: Record<string, any> = { ...clone(found), id: crypto.randomUUID() };
				delete made.password_history;
				delete made.folder_id;
				markVault(made, target);
				there.set(made.id, made);
				plan.target.push(credentialChange(made, made.id));
				plan.copied++;
				group.created.push(made.id);
				group.uses.add(made.id);
				record.credential_id = made.id;
				return;
			}
			delete record.credential_id;
			if (found && !(typeof record.username === 'string' && record.username.trim())) record.username = found.username ?? '';
			plan.unlinked++;
		};

		const before = credentialOf(session.raw, vault.folders);
		const after = credentialOf({ ...session.raw, folder_id: folderId }, target.folders);
		if (before && before.folder === null && before.id !== PERSONAL) carry(obj, before.id);
		else if (before && before.folder !== null && !after) {
			if (before.id === PERSONAL) obj.credential_id = PERSONAL;
			else carry(obj, before.id);
		}
		if (Array.isArray(obj.jump_chain)) {
			for (const hop of obj.jump_chain) {
				const id = hop && typeof hop === 'object' ? hop.credential_id : null;
				if (typeof id !== 'string' || !id || id === OWN || id === PERSONAL) continue;
				carry(hop, id);
			}
		}
		obj.folder_id = folderId;
		delete obj.order;
		markVault(obj, target);
		plan.target.push(sessionChange(obj, recordId));
		group.sessions.push(recordId);
		const list = plan.sources.get(vault.id) ?? [];
		list.push(deleted(session.recordId));
		plan.sources.set(vault.id, list);

		for (const tag of session.tags) {
			const key = tag.toLowerCase();
			if (looks.some((l) => l.name.toLowerCase() === key)) continue;
			const look = vault.tagStyles.find((l) => l.name.toLowerCase() === key);
			if (look) {
				looks.push(look);
				looksAdded = true;
			}
		}
		plan.moved++;
	}
	if (looksAdded) {
		const raw = { ...(target.tagStylesRecord?.raw ?? {}), styles: looks.map((s) => (s.color ? s : { name: s.name, shape: s.shape })) };
		plan.target.push({ id: target.tagStylesRecord?.recordId ?? 'tag-styles', name: 'tag-styles', category: 'custom:tag_styles', data: JSON.stringify(raw) });
	}
	return plan;
}

export interface VaultMoveGroup {
	/** The sessions' records in the target. */
	sessions: string[];
	/** Credential copies this group made there. */
	created: string[];
	/** Credentials there its sessions link to (copies made by any group). */
	uses: Set<string>;
}

type Records = Map<string, { category: string; data: string | null }>;

/** JSON text compared by content, whatever the order of its keys. */
function sameJson(a: string | null | undefined, b: string | null | undefined): boolean {
	if (a == null || b == null) return a == b;
	const canon = (v: any): any =>
		Array.isArray(v) ? v.map(canon) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, canon(v[k])])) : v;
	try {
		return JSON.stringify(canon(JSON.parse(a))) === JSON.stringify(canon(JSON.parse(b)));
	} catch {
		return a === b;
	}
}

/** The sessions and credential copies the move writes into the target, by record id. */
export function vaultMoveWrites(plan: VaultMovePlan): Records {
	const ours = new Set<string>();
	for (const g of plan.groups.values()) for (const id of [...g.sessions, ...g.created]) ours.add(id);
	const out: Records = new Map();
	for (const c of plan.target) if (ours.has(c.id)) out.set(c.id, { category: c.category, data: c.data });
	return out;
}

/**
 * Whether the target holds (`now`) every record the move writes, exactly as
 * written (true), none of them (false), or something else: some, or
 * changed, so another device wrote there too (null).
 */
export function vaultMoveWritten(plan: VaultMovePlan, now: Records): boolean | null {
	const writes = [...vaultMoveWrites(plan)];
	const there = writes.filter(([id]) => now.get(id)?.data != null);
	if (!there.length) return false;
	if (there.length < writes.length) return null;
	return writes.every(([id, w]) => now.get(id)?.category === w.category && sameJson(now.get(id)?.data, w.data)) ? true : null;
}

/**
 * What goes out of the target (`now`, as it is there now) again when the
 * sources in `undo` kept their sessions: those sessions, and the
 * credential copies they made, but only where the record is still as the
 * move wrote it and, for a credential, nothing else links to it now (a
 * moved session, or a record another device changed or added). The rest
 * is `kept`, for the person to sort out. Write the changes with
 * vaultMoveWrites() as the merge's base, so a record changed meanwhile is
 * refused rather than deleted.
 */
export function undoVaultMove(plan: VaultMovePlan, undo: Set<string>, now: Records): { changes: Change[]; kept: number } {
	const writes = vaultMoveWrites(plan);
	const unchanged = (id: string) => {
		const w = writes.get(id);
		const n = now.get(id);
		return !!w && !!n && n.data != null && n.category === w.category && sameJson(n.data, w.data);
	};
	const out: Change[] = [];
	let kept = 0;
	const going = new Set<string>();
	for (const id of undo) {
		for (const s of plan.groups.get(id)?.sessions ?? []) {
			if (now.get(s)?.data == null) continue; // not there (anymore)
			if (unchanged(s)) going.add(s);
			else kept++;
		}
	}
	for (const s of going) out.push(deleted(s));
	for (const id of undo) {
		for (const c of plan.groups.get(id)?.created ?? []) {
			if (now.get(c)?.data == null) continue;
			const linked = [...now].some(([rid, r]) => rid !== c && !going.has(rid) && r.data != null && r.data.includes(c));
			if (!linked && unchanged(c)) out.push(deleted(c));
			else kept++;
		}
	}
	return { changes: out, kept };
}

// ---- The Credentials list's folders ----

const CREDENTIAL_FOLDER = 'custom:credential_folder';

/** A credential folder saved (`recordId`: its record, the folder id for a new one). */
export function credentialFolderChange(raw: Record<string, any>, recordId: string = raw.id): Change {
	return { id: recordId, name: raw.name ?? '', category: CREDENTIAL_FOLDER, data: JSON.stringify(raw) };
}

/** A new credential folder of `vault`, under `parentId`. */
export function newCredentialFolder(vault: Pick<VaultLike, 'id' | 'personal'>, name: string, parentId: string | null): Record<string, any> {
	const raw: Record<string, any> = { id: crypto.randomUUID(), name: name.trim() };
	if (parentId) raw.parent_id = parentId;
	markVault(raw, vault);
	return raw;
}

/** Credentials filed in `folderId` (null: the top), as the app files them. */
export function moveCredentials(vault: VaultLike, ids: string[], folderId: string | null): Change[] {
	const out: Change[] = [];
	for (const id of ids) {
		const c = vault.credentials.get(id);
		if (!c || (c.folder_id ?? null) === folderId) continue;
		const raw = clone(c);
		if (folderId) raw.folder_id = folderId;
		else delete raw.folder_id;
		out.push(credentialChange(raw, vault.credentialRecords?.get(id) ?? id));
	}
	return out;
}

/** A credential folder deleted, as the app does: its credentials and
 *  folders move up a level. */
export function deleteCredentialFolder(vault: VaultLike, folderId: string): Change[] {
	const folders = vault.credentialFolders ?? [];
	const folder = folders.find((f) => f.id === folderId);
	if (!folder) return [];
	const parent = folder.parent_id;
	const out: Change[] = [];
	for (const child of folders.filter((f) => f.parent_id === folderId)) {
		const raw = clone(child.raw);
		if (parent) raw.parent_id = parent;
		else delete raw.parent_id;
		out.push(credentialFolderChange(raw, child.recordId));
	}
	const inside = [...vault.credentials.values()].filter((c) => c.folder_id === folderId).map((c) => String(c.id));
	out.push(...moveCredentials(vault, inside, parent));
	out.push(deleted(folder.recordId));
	return out;
}
