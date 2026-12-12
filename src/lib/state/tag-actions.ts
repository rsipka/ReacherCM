/**
 * Renaming or removing a tag everywhere it is used: each kind of item
 * (sessions, DevOps items, credentials, keys) has a handler that edits its
 * own records, so a tag never half-changes because one list failed.
 */

import { sessionBulkUpdate, sessionList } from '#lib/ipc/sessions.js';
import { savedCredentialList, savedCredentialSetTags } from '#lib/ipc/savedCredentials.js';
import { sshKeyList, sshKeySetTags } from '#lib/ipc/sshkeys.js';
import { hasTag, removeFrom, renameIn, tagKey } from '#lib/sessions/tags.js';
import { k8sClusters, k8sClusterSetTags } from '#lib/ipc/k8s.js';
import { ctrHosts, ctrHostSetTags } from '#lib/ipc/containers.js';
import { listConnections, dbSetConnectionTags } from '#lib/ipc/db.js';
import { ansibleListProjects, ansibleSetProjectTags } from '#lib/ipc/ansible.js';
import { tofuListProjects, tofuSetProjectTags } from '#lib/ipc/tofu.js';
import { clustersChanged } from '#lib/state/k8s.svelte.js';
import { hostsChanged } from '#lib/state/containers.svelte.js';
import * as dbState from '#lib/state/db.svelte.js';
import * as ansible from '#lib/state/ansible.svelte.js';
import * as tofu from '#lib/state/tofu.svelte.js';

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

/** One item at a time, for kinds with a set-tags command per item. */
function eachItem<T extends { id: string; tags?: string[] }>(list: () => Promise<T[]>, set: (id: string, tags: string[]) => Promise<unknown>, changedEvent: string): Handler {
	return async (from, to) => {
		let changed = 0;
		let failed = 0;
		for (const item of await list()) {
			if (!hasTag(item.tags, from)) continue;
			try {
				await set(item.id, to ? renameIn(item.tags ?? [], from, to) : removeFrom(item.tags ?? [], from));
				changed++;
			} catch {
				failed++;
			}
		}
		if (changed) window.dispatchEvent(new CustomEvent(changedEvent));
		return { changed, failed };
	};
}

/** One DevOps kind, read fresh from the backend (the sidebar's copy may be
 *  old, or never loaded), then told to reload when anything changed. */
function devopsKind<T extends { id: string; tags?: string[] | null }>(
	list: () => Promise<T[]>,
	set: (id: string, tags: string[]) => Promise<unknown>,
	reload: () => unknown
): Handler {
	const each = eachItem(async () => (await list()).map((x) => ({ ...x, tags: x.tags ?? [] })), set, 'reach:devops-tags-changed');
	return async (from, to) => {
		const r = await each(from, to);
		if (r.changed) void reload();
		return r;
	};
}

const handlers = new Map<string, Handler>([
	['sessions', sessions],
	['credentials', eachItem(savedCredentialList, savedCredentialSetTags, 'reach:credentials-changed')],
	['keys', eachItem(sshKeyList, sshKeySetTags, 'reach:ssh-keys-changed')],
	['kubernetes', devopsKind(k8sClusters, k8sClusterSetTags, clustersChanged)],
	['containers', devopsKind(ctrHosts, ctrHostSetTags, hostsChanged)],
	['databases', devopsKind(listConnections, dbSetConnectionTags, dbState.loadConnections)],
	['ansible', devopsKind(ansibleListProjects, ansibleSetProjectTags, ansible.loadProjects)],
	['tofu', devopsKind(tofuListProjects, tofuSetProjectTags, tofu.loadProjects)]
]);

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
