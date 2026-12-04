/**
 * Renaming or removing a tag everywhere it is used: each kind of item
 * (sessions, DevOps items, credentials, keys) has a handler that edits its
 * own records, so a tag never half-changes because one list failed.
 */

import { sessionBulkUpdate, sessionList } from '#lib/ipc/sessions.js';
import { hasTag, tagKey } from '#lib/sessions/tags.js';

export interface TagChangeResult {
	changed: number;
	failed: number;
}

/** Renames `from` to `to` (or removes it when `to` is null) on one kind
 *  of item. */
type Handler = (from: string, to: string | null) => Promise<TagChangeResult>;

/** Every spelling of `tag` in these lists (tags match without case). */
export function spellings(lists: readonly (readonly string[])[], tag: string): string[] {
	return [...new Set([tag, ...lists.flat().filter((x) => tagKey(x) === tagKey(tag))])];
}

const sessions: Handler = async (from, to) => {
	const all = await sessionList();
	const holders = all.filter((s) => hasTag(s.tags, from));
	if (!holders.length) return { changed: 0, failed: 0 };
	const res = await sessionBulkUpdate(
		holders.map((s) => s.id),
		{ tags_remove: spellings(holders.map((s) => s.tags), from), ...(to ? { tags_add: [to] } : {}) }
	);
	window.dispatchEvent(new CustomEvent('reach:sessions-changed'));
	return {
		changed: res.results.filter((r) => r.status === 'changed').length,
		failed: res.results.filter((r) => r.status === 'failed').length
	};
};

const handlers = new Map<string, Handler>([['sessions', sessions]]);

/** Adds (or replaces) the handler for another kind of item. */
export function registerTagHandler(kind: string, h: Handler): void {
	handlers.set(kind, h);
}

async function run(from: string, to: string | null): Promise<TagChangeResult> {
	const total = { changed: 0, failed: 0 };
	for (const h of handlers.values()) {
		try {
			const r = await h(from, to);
			total.changed += r.changed;
			total.failed += r.failed;
		} catch {
			total.failed += 1;
		}
	}
	return total;
}

export function renameTagEverywhere(from: string, to: string): Promise<TagChangeResult> {
	return run(from, to);
}

export function removeTagEverywhere(tag: string): Promise<TagChangeResult> {
	return run(tag, null);
}
