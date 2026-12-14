// The session list as the desktop app shows it: each vault's folders,
// nested, with the sessions inside in the folder's order.

import { t } from '../../../src/lib/i18n';
import { byHost, byName, bySavedOrder } from '#lib/sessions/folder-tree.js';
import type { Folder, Session, VaultView } from './vault';

/** A vault's name as people see it: the personal one is "Private", as in the app. */
export function vaultLabel(vault: VaultView): string {
	if (vault.personal) return t('web.vault_private');
	return vault.name || t('web.vault_unnamed');
}

/** What the session list's menu can ask for. */
export type Action =
	| 'connect'
	| 'edit'
	| 'duplicate'
	| 'trash'
	| 'new-session'
	| 'new-folder'
	| 'rename'
	| 'delete-folder'
	| 'credentials'
	| 'keys'
	| 'vault-trash'
	| 'tags'
	| 'vault-move'
	| 'edit-inside';

/** What the bar over selected sessions can ask for. */
export type BulkAction = 'edit' | 'move' | 'vault' | 'trash';

/** A session picked with the vault it is in. */
export interface Picked {
	vault: VaultView;
	session: Session;
}

/** The parts of a vault's own page (VaultPanel). */
export type VaultTab = 'credentials' | 'keys' | 'trash' | 'tags';

export interface Target {
	vault: VaultView;
	session?: Session;
	folder?: Folder;
}

export interface Node {
	folder: Folder;
	sessions: Session[];
	children: Node[];
	/** Sessions here and in every folder below. */
	total: number;
}

export interface Tree {
	roots: Node[];
	/** Sessions in no folder. */
	loose: Session[];
}

function ordered(list: Session[], sort: Folder['session_sort']): Session[] {
	if (sort === 'name') return byName(list);
	if (sort === 'host') return byHost(list);
	return bySavedOrder(list);
}

/** The tree of one vault, every folder as the app shows it. With `keep`
 *  (a search), only the sessions it accepts and the folders holding them. */
export function buildTree(folders: Folder[], sessions: Session[], keep?: (s: Session) => boolean): Tree {
	const nodes = new Map<string, Node>(folders.map((folder) => [folder.id, { folder, sessions: [], children: [], total: 0 }]));
	const loose: Session[] = [];
	for (const s of sessions) {
		if (keep && !keep(s)) continue;
		const node = s.folderId ? nodes.get(s.folderId) : undefined;
		if (node) node.sessions.push(s);
		else loose.push(s);
	}
	const roots: Node[] = [];
	for (const folder of folders) {
		const node = nodes.get(folder.id)!;
		const parent = folder.parent_id ? nodes.get(folder.parent_id) : undefined;
		if (parent && !cycle(folder.id, folders)) parent.children.push(node);
		else roots.push(node);
	}
	function finish(node: Node): Node | null {
		const children = node.children.map(finish).filter((c): c is Node => c !== null);
		const total = node.sessions.length + children.reduce((sum, c) => sum + c.total, 0);
		// A search shows only where its matches are.
		if (total === 0 && keep) return null;
		return { ...node, sessions: ordered(node.sessions, node.folder.session_sort), children, total };
	}
	return {
		roots: roots.map(finish).filter((n): n is Node => n !== null),
		loose: bySavedOrder(loose)
	};
}

function cycle(id: string, folders: Folder[]): boolean {
	const byId = new Map(folders.map((f) => [f.id, f]));
	const seen = new Set<string>();
	let current = byId.get(id)?.parent_id ?? null;
	while (current) {
		if (current === id || seen.has(current)) return true;
		seen.add(current);
		current = byId.get(current)?.parent_id ?? null;
	}
	return false;
}

/** Does a session match the search? Every word must match somewhere;
 *  `tag:x` matches a tag, `type:ssh` the kind. */
export function matcher(query: string): ((s: Session) => boolean) | undefined {
	const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	if (!words.length) return undefined;
	return (s) =>
		words.every((word) => {
			if (word.startsWith('tag:')) return s.tags.some((tag) => tag.toLowerCase() === word.slice(4));
			if (word.startsWith('type:')) return s.kind.toLowerCase() === word.slice(5);
			return [s.name, s.host, s.username, s.folder, s.kind, ...s.tags].some((v) => v.toLowerCase().includes(word));
		});
}
