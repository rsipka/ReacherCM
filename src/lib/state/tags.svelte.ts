/**
 * Tag looks for every list: the user's own and each shared vault's, read
 * once the vault is open and again after a sync brings changes in.
 */

import { listen } from '@tauri-apps/api/event';
import { tagStylesList, tagStylesSave } from '#lib/ipc/tags.js';
import { markersFor, type Marker, type TagStyle, type VaultTagStyles } from '#lib/sessions/tags.js';

let all = $state<VaultTagStyles[]>([]);
let loaded = false;
let listening = false;

function ensure(): void {
	if (!listening) {
		listening = true;
		void listen('vault-synced', () => void refreshTagStyles()).catch(() => {});
	}
	if (!loaded) void refreshTagStyles();
}

export async function refreshTagStyles(): Promise<VaultTagStyles[]> {
	loaded = true;
	try {
		const next = await tagStylesList();
		// Assigning an empty list again would wake every reader, which asks
		// again: a loop of requests while nothing is stored.
		if (next.length || all.length) all = next;
		// Nothing may mean the vault is not open yet: asked again next time.
		if (!next.length) loaded = false;
	} catch {
		loaded = false;
	}
	return all;
}

/** Every vault's looks. */
export function getTagStyles(): VaultTagStyles[] {
	ensure();
	return all;
}

/** One vault's own list (null: the user's own), as stored. */
export function stylesOf(vaultId: string | null): TagStyle[] {
	ensure();
	return all.find((x) => x.vaultId === vaultId)?.styles ?? [];
}

/** The markers an item with these tags shows. */
export function tagMarkers(tags: readonly string[] | undefined | null, vaultId: string | null | undefined): Marker[] {
	ensure();
	if (!tags?.length) return [];
	return markersFor(all, tags, vaultId);
}

export async function saveTagStyles(vaultId: string | null, styles: TagStyle[]): Promise<void> {
	const saved = await tagStylesSave(vaultId, styles);
	const rest = all.filter((x) => x.vaultId !== vaultId);
	all = vaultId === null ? [{ vaultId, styles: saved }, ...rest] : [...rest, { vaultId, styles: saved }];
}

// ---- Tags in use, for suggestions and Settings > Tags ----------------------

/** Each list (sessions, DevOps, credentials, keys) reports the tags of its
 *  items: one entry per item, so counts are per item. */
let sources = $state<Record<string, string[][]>>({});

export function reportTags(source: string, lists: string[][]): void {
	const prev = sources[source];
	if (prev && JSON.stringify(prev) === JSON.stringify(lists)) return;
	sources[source] = lists;
}

/** Every item's tag list, by source. */
export function tagSources(): Record<string, string[][]> {
	return sources;
}

/** Every tag known: styled ones in catalogue order, then the rest by name. */
export function knownTags(): string[] {
	ensure();
	const seen = new Set<string>();
	const out: string[] = [];
	const add = (t: string) => {
		const k = t.trim().toLowerCase();
		if (!k || seen.has(k)) return;
		seen.add(k);
		out.push(t.trim());
	};
	for (const v of all) for (const s of v.styles) add(s.name);
	const rest = Object.values(sources).flat(2).sort((a, b) => a.localeCompare(b));
	for (const t of rest) add(t);
	return out;
}
