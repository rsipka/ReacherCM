// How the session list orders sessions, with the desktop app's rules
// (SessionList.svelte, #lib/sessions/folder-tree): the list's own sort
// (kept in this browser), a folder's synced "Sort sessions" that overrides
// it, and the saved order (Move up/down, drag, Sort by name once). Pure, so
// the rules are tested in Node (scripts/web-order-test.mjs).

import { byHost, byName, bySavedOrder, moveStep } from '#lib/sessions/folder-tree.js';
import type { Change } from './edit';
import { orderChanges, type FolderLike, type SessionLike } from './bulk.ts';

/** The list's sort, as the app's toolbar offers it. */
export type ListSort = 'default' | 'name' | 'host' | 'recent';
/** A folder's own sort; null follows the list. */
export type FolderSort = 'manual' | 'name' | 'host' | null;

export const LIST_SORTS: readonly [ListSort, string][] = [
	['default', 'session.sort_default'],
	['name', 'session.sort_name'],
	['host', 'session.sort_host'],
	['recent', 'session.sort_recent']
];

export const FOLDER_SORTS: readonly [FolderSort, string][] = [
	[null, 'folder.sort_follow_list'],
	['manual', 'session.sort_default'],
	['name', 'session.sort_name'],
	['host', 'session.sort_host']
];

interface Sortable {
	id: string;
	name: string;
	host: string;
	port: number;
	order?: number | null;
}

/** As the list's sort says; Recent puts the ones used lately here first
 *  (newest first), the rest after in their saved order. */
export function sortList<T extends Sortable>(list: T[], sort: ListSort, recent: readonly string[] = []): T[] {
	if (sort === 'name') return byName(list);
	if (sort === 'host') return byHost(list);
	const saved = bySavedOrder(list);
	if (sort !== 'recent') return saved;
	const rank = (s: T) => {
		const i = recent.indexOf(s.id);
		return i < 0 ? recent.length : i;
	};
	return saved
		.map((s, i) => ({ s, i }))
		.sort((a, b) => rank(a.s) - rank(b.s) || a.i - b.i)
		.map(({ s }) => s);
}

/** A folder's sessions: its own sort, else the list's. */
export function sortIn<T extends Sortable>(list: T[], folderSort: FolderSort | undefined, listSort: ListSort, recent: readonly string[] = []): T[] {
	if (folderSort === 'manual') return bySavedOrder(list);
	if (folderSort === 'name') return byName(list);
	if (folderSort === 'host') return byHost(list);
	return sortList(list, listSort, recent);
}

/** Moving sessions within a folder needs it to show them all in their saved
 *  order: with another sort or a search on, a step would jump over hidden ones. */
export function canReorder(folderSort: FolderSort | undefined, listSort: ListSort, searching: boolean): boolean {
	if (searching) return false;
	return folderSort ? folderSort === 'manual' : listSort === 'default';
}

/** The folder's sessions with one moved a step up (-1) or down (+1), as
 *  records to write; none when it is already at that end. */
export function stepChanges(shown: SessionLike[], id: string, step: -1 | 1, folderId: string | null): Change[] {
	const ids = shown.map((s) => s.id);
	const next = moveStep(ids, id, step);
	if (next === ids) return [];
	return orderChanges(shown, next, folderId);
}

/** A folder's "Sort sessions" (synced with the folder). */
export function folderSortChange(folder: FolderLike, sort: FolderSort): Change {
	// Plain JSON copy: the page's state proxies can't be structured-cloned.
	const raw: Record<string, any> = { ...JSON.parse(JSON.stringify(folder.raw ?? {})), id: folder.id, name: folder.name, parent_id: folder.parent_id ?? null };
	if (sort) raw.session_sort = sort;
	else delete raw.session_sort;
	return { id: folder.recordId ?? folder.id, name: folder.name, category: 'folder', data: JSON.stringify(raw) };
}

/** "Sort by name once": the saved order of a folder's sessions, and of every
 *  folder inside it, rewritten by name. Folders sorted by name or host on
 *  their own keep theirs. */
export function sortByNameChanges(
	folders: (FolderLike & { session_sort?: FolderSort })[],
	sessions: (SessionLike & { name: string })[],
	folderId: string
): Change[] {
	const inside = new Set([folderId]);
	for (let grew = true; grew; ) {
		grew = false;
		for (const f of folders) {
			if (f.parent_id && inside.has(f.parent_id) && !inside.has(f.id)) {
				inside.add(f.id);
				grew = true;
			}
		}
	}
	const out: Change[] = [];
	for (const id of inside) {
		const sort = folders.find((f) => f.id === id)?.session_sort;
		if (sort === 'name' || sort === 'host') continue;
		const own = byName(sessions.filter((s) => s.folderId === id));
		out.push(...orderChanges(own, own.map((s) => s.id), id));
	}
	return out;
}
