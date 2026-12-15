// The account's vaults, opened in the browser with the identity the master
// password unlocks. Changes are written back by lib/edit.ts.

import { api } from './auth';
import type { Transfer } from './approval';
import { reader, readerError, type WebIdentity } from './wasm';
import type { TagStyle } from '#lib/sessions/tags.js';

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
	/** The vault record holding it: the session id, or `__sessions___<id>`
	 *  for one copied into the personal vault under another name. */
	recordId: string;
	name: string;
	kind: string;
	host: string;
	port: number;
	username: string;
	/** The folder's path, for search ("Servers / Lab"). */
	folder: string;
	folderId: string | null;
	tags: string[];
	/** The detected or picked OS, for its logo. */
	os: string | null;
	favorite: boolean;
	/** Its place in its folder (the desktop app's manual order). */
	order: number | null;
	/** The whole saved session, for connecting. Kept only while unlocked. */
	raw: Record<string, any>;
}

/** A session folder, as the desktop app saves it. */
export interface Folder {
	id: string;
	/** The vault record holding it (see Session.recordId). */
	recordId?: string;
	name: string;
	parent_id: string | null;
	icon?: string | null;
	color?: string | null;
	session_sort?: 'manual' | 'name' | 'host' | null;
	/** The folder as saved, so a change keeps what the page does not show. */
	raw?: Record<string, any>;
}

/** An imported SSH key (the app's `ssh_key` records; keys kept for
 *  selected devices only are sealed for those and not readable here). */
export interface SshKey {
	id: string;
	recordId: string;
	name: string;
	private_key: string;
	passphrase?: string;
	public_key?: string;
}

/** The id an item had in the app's internal vault it was copied from
 *  (`__ssh_keys___<id>` in the personal vault), else the record's own. */
function plainId(recordId: string): string {
	const m = /^__[a-z_]+?__(?:_)(.+)$/.exec(recordId);
	return m ? m[1] : recordId;
}

function sshKeys(opened: Opened): SshKey[] {
	const out: SshKey[] = [];
	for (const item of opened.items) {
		if (item.category !== 'ssh_key' || !item.data) continue;
		try {
			const k = JSON.parse(item.data);
			// The app stores keys in camelCase (privateKey, publicKey);
			// snake_case is read too.
			const text = (a: unknown, b: unknown) => (typeof a === 'string' ? a : typeof b === 'string' ? b : undefined);
			const privateKey = text(k?.privateKey, k?.private_key);
			if (!privateKey) continue;
			out.push({
				id: plainId(item.id),
				recordId: item.id,
				name: item.name,
				private_key: privateKey,
				passphrase: text(k.passphrase, undefined),
				public_key: text(k.publicKey, k.public_key)
			});
		} catch {
			/* skip a damaged record */
		}
	}
	return out.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
}

/** The person's pick for "My default key" (a setting record). */
function defaultKey(opened: Opened): string | null {
	const item = opened.items.find((i) => plainId(i.id) === 'ssh_default_key' && i.data);
	return item?.data?.trim() || null;
}

/** A session in a vault's Trash (the app's `trash` records). */
export interface Trashed {
	recordId: string;
	name: string;
	host: string;
	/** When it was deleted, in seconds since the epoch. */
	at: number;
	folderPath: string | null;
	/** The session as stored, with its `trash` mark. */
	raw: Record<string, any>;
}

/** A folder of the Credentials list (the app's `custom:credential_folder`
 *  records): only keeps credentials in order, in its own vault. */
export interface CredentialFolder {
	id: string;
	recordId: string;
	name: string;
	parent_id: string | null;
	icon: string | null;
	color: string | null;
	/** The folder as saved, so a change keeps what the page does not show. */
	raw: Record<string, any>;
}

function credentialFolders(opened: Opened): CredentialFolder[] {
	const out: CredentialFolder[] = [];
	for (const item of opened.items) {
		if (item.category !== 'custom:credential_folder' || !item.data) continue;
		try {
			const f = JSON.parse(item.data);
			if (typeof f?.name !== 'string') continue;
			const id = typeof f.id === 'string' ? f.id : plainId(item.id);
			if (out.some((o) => o.id === id)) continue;
			out.push({
				id,
				recordId: item.id,
				name: f.name,
				parent_id: typeof f.parent_id === 'string' && f.parent_id ? f.parent_id : null,
				icon: typeof f.icon === 'string' ? f.icon : null,
				color: typeof f.color === 'string' ? f.color : null,
				raw: f
			});
		} catch {
			/* skip a damaged record */
		}
	}
	return out.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
}

/** Where a vault is stored and how to write it (see lib/edit.ts). */
export interface VaultSource {
	path: string;
	organization?: {
		id: string;
		role: string;
		key_epoch: number;
		wrapped_key?: string;
		/** The owner key the approving device verified. */
		owner: string;
	};
}

export interface VaultView {
	id: string;
	name: string;
	organization?: string;
	/** The account's own vault: its tag looks apply everywhere. */
	personal?: boolean;
	sessions: Session[];
	folders: Folder[];
	/** How its tags look (the desktop app's Tag looks). */
	tagStyles: TagStyle[];
	/** Saved credentials by id, for sessions that log in with one. */
	credentials: Map<string, Record<string, any>>;
	/** The vault record of each saved credential, by credential id. */
	credentialRecords?: Map<string, string>;
	/** Sessions in its Trash, newest first. */
	trash?: Trashed[];
	/** The Credentials list's folders. */
	credentialFolders?: CredentialFolder[];
	/** Imported SSH keys kept for every device, by key id (personal vault). */
	sshKeys?: SshKey[];
	/** The reader's own login for sessions and folders that ask for each
	 *  person's own, by session or folder id (personal vault). */
	loginChoices?: Map<string, string>;
	/** The person's command snippets (personal vault). */
	snippets?: Snippet[];
	/** Saved Kubernetes clusters, kubeconfigs included (personal vault). */
	clusters?: SavedCluster[];
	/** The key "My default key" means, when picked (personal vault). */
	defaultKey?: string | null;
	/** The record holding the tag looks, when there is one. */
	tagStylesRecord?: { recordId: string; raw: Record<string, any> };
	/** Every record as read, by record id: what edits started from, so a
	 *  save can tell another device's change from its own (lib/merge.ts). */
	records?: Map<string, { category: string; data: string | null }>;
	/** Translation key when the vault did not open. */
	error?: string;
	/** Set when the vault opened: where it is written. */
	source?: VaultSource;
	/** The account may only read it (an organization viewer). */
	readOnly?: boolean;
}

export async function unlock(transfer: Transfer, password: string): Promise<WebIdentity> {
	const { WebIdentity } = await reader();
	const id = transfer.identity;
	return WebIdentity.unlock(id.user_uuid, id.salt, id.encrypted_key, id.nonce, id.public_key, password);
}

/**
 * Read a vault bundle, as every read of one goes (lib/edit.ts too): with
 * the header that says this browser can open a restored vault, which Sync
 * otherwise refuses (426). Null only for a vault that Sync says has no
 * bundle yet; any other 404 (a proxy, another service at the address) is
 * a failure, not an empty vault.
 */
export async function fetchBundle(path: string, init: RequestInit = {}): Promise<Response> {
	const headers = new Headers(init.headers);
	headers.set('X-Reacher-Vault-History', '1');
	return api(path, { ...init, headers });
}

/** Whether a 404 is Sync's own "this vault has no bundle yet". */
export function bundleMissing(response: Response): boolean {
	return response.status === 404 && response.headers.get('X-Reacher-Vault-Missing') === '1';
}

async function bundle(path: string): Promise<Uint8Array | null> {
	const response = await fetchBundle(path);
	if (bundleMissing(response)) return null;
	if (!response.ok) throw new Error('web.vault_download_failed');
	return new Uint8Array(await response.arrayBuffer());
}

function folders(opened: Opened): Folder[] {
	const out: Folder[] = [];
	for (const item of opened.items) {
		if (item.category !== 'folder' || !item.data) continue;
		try {
			const f = JSON.parse(item.data);
			if (typeof f?.id !== 'string' || typeof f?.name !== 'string') continue;
			out.push({
				id: f.id,
				recordId: item.id,
				name: f.name,
				parent_id: typeof f.parent_id === 'string' ? f.parent_id : null,
				icon: typeof f.icon === 'string' ? f.icon : null,
				color: typeof f.color === 'string' ? f.color : null,
				session_sort: ['manual', 'name', 'host'].includes(f.session_sort) ? f.session_sort : null,
				raw: f
			});
		} catch {
			/* not a folder record */
		}
	}
	return out.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
}

function tagStyles(opened: Opened): TagStyle[] {
	const item = opened.items.find((i) => i.category === 'custom:tag_styles' && i.data);
	if (!item?.data) return [];
	try {
		const styles = JSON.parse(item.data)?.styles;
		return Array.isArray(styles) ? styles.filter((s) => typeof s?.name === 'string' && typeof s?.shape === 'string') : [];
	} catch {
		return [];
	}
}

/** A folder's path from the top, "Servers / Lab". */
function folderPath(id: string, byId: Map<string, Folder>): string {
	const names: string[] = [];
	const seen = new Set<string>();
	let current: string | null = id;
	while (current && !seen.has(current)) {
		seen.add(current);
		const folder = byId.get(current);
		if (!folder) break;
		names.push(folder.name);
		current = folder.parent_id;
	}
	return names.reverse().join(' / ');
}

function sessions(opened: Opened, list: Folder[]): Session[] {
	const byId = new Map(list.map((f) => [f.id, f]));
	const out: Session[] = [];
	for (const item of opened.items) {
		if (item.category !== 'session' || !item.data) continue;
		try {
			const s = JSON.parse(item.data);
			out.push({
				id: s.id ?? item.id,
				recordId: item.id,
				name: s.name ?? item.name,
				kind: s.kind ?? 'ssh',
				host: s.host ?? '',
				port: s.port ?? 0,
				username: s.username ?? '',
				folder: s.folder_id && byId.has(s.folder_id) ? folderPath(s.folder_id, byId) : '',
				folderId: s.folder_id && byId.has(s.folder_id) ? s.folder_id : null,
				tags: Array.isArray(s.tags) ? s.tags : [],
				os: typeof s.detected_os === 'string' ? s.detected_os : null,
				favorite: s.favorite === true,
				order: typeof s.order === 'number' ? s.order : null,
				raw: s
			});
		} catch {
			/* skip a damaged record */
		}
	}
	return out;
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

/** A saved command (the app's Snippets). */
export interface Snippet {
	id: string;
	name: string;
	command: string;
	description?: string;
	tags: string[];
}

/** The person's snippets, by name. */
function snippets(opened: Opened): Snippet[] {
	const out: Snippet[] = [];
	for (const item of opened.items) {
		if (item.category !== 'custom:snippet' || !item.data) continue;
		try {
			const s = JSON.parse(item.data);
			if (typeof s?.command !== 'string' || !s.command) continue;
			out.push({
				id: typeof s.id === 'string' ? s.id : item.id,
				name: typeof s.name === 'string' && s.name ? s.name : s.command,
				command: s.command,
				description: typeof s.description === 'string' ? s.description : undefined,
				tags: Array.isArray(s.tags) ? s.tags.filter((x: unknown): x is string => typeof x === 'string') : []
			});
		} catch {
			/* skip */
		}
	}
	return out.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
}

/** A Kubernetes cluster saved in the app's DevOps page. */
export interface SavedCluster {
	id: string;
	name: string;
	kubeconfig: string;
	context: string;
	route: { kind: string; sessionId?: string };
	through: Record<string, any>[] | null;
	environment: string;
	readOnly: boolean;
	namespace: string | null;
	lastUsedAt: number;
	tags: string[];
}

/** The saved clusters (the app's `custom:k8s_cluster`), last used first. */
function clusters(opened: Opened): SavedCluster[] {
	const out: SavedCluster[] = [];
	for (const item of opened.items) {
		if (item.category !== 'custom:k8s_cluster' || !item.data) continue;
		try {
			const c = JSON.parse(item.data);
			if (c?.type !== 'cluster' || typeof c.kubeconfig !== 'string' || typeof c.id !== 'string') continue;
			out.push({
				id: c.id,
				name: typeof c.name === 'string' && c.name ? c.name : c.context || c.id,
				kubeconfig: c.kubeconfig,
				context: typeof c.context === 'string' ? c.context : '',
				route: c.route && typeof c.route.kind === 'string' ? c.route : { kind: 'direct' },
				through: Array.isArray(c.through) ? c.through : null,
				environment: typeof c.environment === 'string' ? c.environment : 'none',
				readOnly: c.readOnly === true,
				namespace: typeof c.namespace === 'string' && c.namespace ? c.namespace : null,
				lastUsedAt: typeof c.lastUsedAt === 'number' ? c.lastUsedAt : 0,
				tags: Array.isArray(c.tags) ? c.tags.filter((x: unknown): x is string => typeof x === 'string') : []
			});
		} catch {
			/* skip */
		}
	}
	return out.sort((a, b) => b.lastUsedAt - a.lastUsedAt || a.name.localeCompare(b.name, undefined, { numeric: true }));
}

/** The person's own login choices (the app's `custom:personal_login`). */
function loginChoices(opened: Opened): Map<string, string> {
	const out = new Map<string, string>();
	for (const item of opened.items) {
		if (item.category !== 'custom:personal_login' || !item.data) continue;
		try {
			const c = JSON.parse(item.data);
			if (typeof c?.target === 'string' && typeof c?.credential_id === 'string') out.set(c.target, c.credential_id);
		} catch {
			/* skip */
		}
	}
	return out;
}

function credentialRecords(opened: Opened): Map<string, string> {
	const out = new Map<string, string>();
	for (const item of opened.items) {
		if (item.category !== 'credential' || !item.data) continue;
		try {
			const c = JSON.parse(item.data);
			if (c?.id) out.set(c.id, item.id);
		} catch {
			/* skip */
		}
	}
	return out;
}

function trash(opened: Opened): Trashed[] {
	const out: Trashed[] = [];
	for (const item of opened.items) {
		if (item.category !== 'trash' || !item.data) continue;
		try {
			const s = JSON.parse(item.data);
			const mark = s?.trash ?? {};
			out.push({
				recordId: item.id,
				name: s.name ?? item.name,
				host: s.host ?? '',
				at: typeof mark.at === 'number' ? mark.at : item.updated_at,
				folderPath: typeof mark.folder_path === 'string' ? mark.folder_path : null,
				raw: s
			});
		} catch {
			/* skip a damaged record */
		}
	}
	return out.sort((a, b) => b.at - a.at);
}

function tagStylesRecord(opened: Opened): VaultView['tagStylesRecord'] {
	const item = opened.items.find((i) => i.category === 'custom:tag_styles' && i.data);
	if (!item?.data) return undefined;
	try {
		const raw = JSON.parse(item.data);
		return raw && typeof raw === 'object' ? { recordId: item.id, raw } : undefined;
	} catch {
		return undefined;
	}
}

function failure(error: unknown): string {
	const code = readerError(error);
	if (code.startsWith('web.')) return code;
	return code === 'untrusted_key' ? 'web.vault_untrusted' : code === 'newer_format' ? 'web.vault_newer' : 'web.vault_failed';
}

function view(id: string, opened: Opened, extra: Partial<VaultView> = {}): VaultView {
	const list = folders(opened);
	return {
		id,
		name: opened.info.name,
		sessions: sessions(opened, list),
		folders: list,
		tagStyles: tagStyles(opened),
		credentials: credentials(opened),
		credentialRecords: credentialRecords(opened),
		trash: trash(opened),
		credentialFolders: credentialFolders(opened),
		tagStylesRecord: tagStylesRecord(opened),
		sshKeys: sshKeys(opened),
		defaultKey: defaultKey(opened),
		loginChoices: loginChoices(opened),
		records: new Map(opened.items.map((i) => [i.id, { category: i.category, data: i.data }])),
		snippets: snippets(opened),
		clusters: clusters(opened),
		...extra
	};
}

function empty(id: string, extra: Partial<VaultView> = {}): VaultView {
	return { id, name: '', sessions: [], folders: [], tagStyles: [], credentials: new Map(), ...extra };
}

/** Reopen the exact bytes accepted by Sync without downloading them again. */
export function openView(identity: WebIdentity, id: string, source: VaultSource, data: Uint8Array, organization?: string): VaultView {
	const org = source.organization;
	if (!org) return view(id, identity.openVault(data) as Opened, { personal: true, source });
	const opened = identity.openOrganizationVault(data, org.id, id, org.role, org.key_epoch, org.wrapped_key, org.owner) as Opened;
	return view(id, opened, { organization, readOnly: org.role === 'viewer', source });
}

// Sync has four bundle slots across all clients. Use two workers and
// preserve the server's ordering regardless of which request finishes first.
async function parallel<T, R>(items: T[], run: (item: T) => Promise<R>): Promise<R[]> {
	const results: R[] = [];
	let next = 0;
	async function worker() {
		while (next < items.length) {
			const index = next++;
			results[index] = await run(items[index]);
		}
	}
	await Promise.all([worker(), worker()]);
	return results;
}

interface Organization { id: string; name: string }
interface Access { id: string; role: string; key_epoch: number; wrapped_key?: string }

async function sharedVaults() {
	const response = await api('/api/v1/organizations');
	if (!response.ok) return [];
	const organizations: Organization[] = await response.json();
	const lists = await parallel(organizations, async (org) => {
		const list = await api(`/api/v1/organizations/${org.id}/vaults`);
		const grants: Access[] = list.ok ? await list.json() : [];
		return grants.map((access) => ({ org, access }));
	});
	return lists.flat();
}

/** Every vault this identity can open: the personal one and organization vaults. */
export async function load(identity: WebIdentity, transfer: Transfer): Promise<VaultView[]> {
	const personal = transfer.identity.internal_vault_ids?.__personal__;
	const path = `/api/v1/vaults/${encodeURIComponent(personal ?? '')}/bundle`;
	// Fetch the personal bundle during discovery. Do not use the identity
	// until discovery succeeds, since a failed unlock frees it.
	const [data, shared] = await Promise.all([
		personal ? bundle(path).catch((error) => ({ error: failure(error) })) : null,
		sharedVaults()
	]);
	const views: VaultView[] = [];
	if (personal && data) {
		try {
			views.push('error' in data ? empty(personal, { personal: true, error: data.error }) : openView(identity, personal, { path }, data));
		} catch (error) {
			views.push(empty(personal, { personal: true, error: failure(error) }));
		}
	}
	const others = await parallel(shared, async ({ org, access }) => {
		const trusted = transfer.organizations.find(
			(o) => o.organization.toLowerCase() === org.id.toLowerCase() && o.vault.toLowerCase() === access.id.toLowerCase()
		);
		if (!trusted) return empty(access.id, { organization: org.name, error: 'web.vault_not_approved' });
		const source = {
			path: `/api/v1/organizations/${org.id}/vaults/${access.id}/bundle`,
			organization: { id: org.id, role: access.role, key_epoch: access.key_epoch, wrapped_key: access.wrapped_key, owner: trusted.owner }
		};
		try {
			const bytes = await bundle(source.path);
			return bytes ? openView(identity, access.id, source, bytes, org.name) : empty(access.id, { organization: org.name });
		} catch (error) {
			return empty(access.id, { organization: org.name, error: failure(error) });
		}
	});
	return views.concat(others);
}
