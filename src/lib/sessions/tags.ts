/**
 * Tags: the words sessions, DevOps items, credentials and keys are filed
 * under, and how a tag looks (a coloured circle, square or hexagon beside
 * the item, or nothing).
 *
 * Pure rules, with no state, so scripts/tags-test.mjs runs them as they are.
 * Tags match without regard to case: "Production" is "production".
 */

export type TagShape = 'none' | 'circle' | 'square' | 'hexagon';

export interface TagStyle {
	name: string;
	shape: TagShape;
	/** A colour name (red, blue…) or #rrggbb; none: the theme's text colour. */
	color?: string | null;
}

/** One vault's looks: vaultId null for the user's own. */
export interface VaultTagStyles {
	vaultId: string | null;
	styles: TagStyle[];
}

export const TAG_SHAPES: TagShape[] = ['none', 'circle', 'square', 'hexagon'];

/** At most this many markers beside an item, then "+N". */
export const MAX_MARKERS = 5;

export function tagKey(tag: string): string {
	return tag.trim().toLowerCase();
}

/** Tags typed as "a, b, c": trimmed, empty ones and case duplicates dropped. */
export function parseTags(text: string): string[] {
	return uniqueTags(text.split(','));
}

export function uniqueTags(tags: readonly string[]): string[] {
	const seen = new Set<string>();
	const out: string[] = [];
	for (const raw of tags) {
		const tag = raw.trim();
		if (!tag || seen.has(tagKey(tag))) continue;
		seen.add(tagKey(tag));
		out.push(tag);
	}
	return out;
}

export function hasTag(tags: readonly string[] | undefined | null, tag: string): boolean {
	const k = tagKey(tag);
	return (tags ?? []).some((x) => tagKey(x) === k);
}

/**
 * The look of `tag` for an item in `vaultId` (null: the user's own): the
 * item's vault's look first, so everyone in a shared vault sees the same,
 * then the user's own. Undefined: no look, so no marker.
 */
export function resolveStyle(all: readonly VaultTagStyles[], tag: string, vaultId: string | null | undefined): TagStyle | undefined {
	const k = tagKey(tag);
	const find = (v: string | null) => all.find((x) => x.vaultId === v)?.styles.find((s) => tagKey(s.name) === k);
	return (vaultId ? find(vaultId) : undefined) ?? find(null);
}

/** Where a tag sits in the order markers are drawn in. */
function rank(all: readonly VaultTagStyles[], tag: string, vaultId: string | null | undefined): number {
	const k = tagKey(tag);
	const lists = vaultId ? [vaultId, null] : [null];
	let base = 0;
	for (const v of lists) {
		const styles = all.find((x) => x.vaultId === v)?.styles ?? [];
		const i = styles.findIndex((s) => tagKey(s.name) === k);
		if (i >= 0) return base + i;
		base += styles.length;
	}
	return Number.MAX_SAFE_INTEGER;
}

export interface Marker {
	tag: string;
	shape: Exclude<TagShape, 'none'>;
	color: string | null;
}

/** The markers an item shows: its tags that have a shape, in the
 *  catalogue's order. Tags without one show nothing. */
export function markersFor(all: readonly VaultTagStyles[], tags: readonly string[] | undefined | null, vaultId: string | null | undefined): Marker[] {
	const out: (Marker & { r: number })[] = [];
	for (const tag of uniqueTags(tags ?? [])) {
		const s = resolveStyle(all, tag, vaultId);
		if (!s || s.shape === 'none') continue;
		out.push({ tag, shape: s.shape, color: s.color ?? null, r: rank(all, tag, vaultId) });
	}
	return out.sort((a, b) => a.r - b.r).map(({ r: _r, ...m }) => m);
}

export interface TagQuery {
	/** Every one of these tags (tag:x). */
	include: string[];
	/** None of these (-tag:x). */
	exclude: string[];
	/** What is left to search for as text. */
	text: string;
	/** With OR between terms: each part on its own, any one passing is
	 *  enough. Unset without OR. */
	any?: { include: string[]; exclude: string[] }[];
}

/**
 * Splits `tag:` and `-tag:` terms out of a search. A tag with spaces is
 * written in quotes: tag:"web servers". Terms next to each other must all
 * hold (AND, which may also be written); OR between them is enough for
 * either: `tag:prod AND tag:debian OR tag:lab`.
 */
export function parseTagQuery(query: string): TagQuery {
	const parts: { include: string[]; exclude: string[] }[] = [{ include: [], exclude: [] }];
	let terms = 0;
	// The Sessions list's other terms (type:, folder:, is:, see
	// search-query.ts) are not text either: they are taken out unused.
	const rest = query.replace(/(^|\s)(?:(-?)(tag|type|folder|is):(?:"([^"]*)"?|(\S+))|(OR|AND)(?=\s|$))/gi, (m: string, lead: string, neg?: string, key?: string, quoted?: string, bare?: string, op?: string) => {
		if (op) {
			// Only in capitals: "or" is a word to search for.
			if (op !== 'OR' && op !== 'AND') return m;
			if (op === 'OR' && (parts.at(-1)!.include.length || parts.at(-1)!.exclude.length)) parts.push({ include: [], exclude: [] });
			return lead;
		}
		if (!key) return m;
		terms++;
		const tag = (quoted ?? bare ?? '').trim();
		const part = parts.at(-1)!;
		if (tag && key.toLowerCase() === 'tag') (neg ? part.exclude : part.include).push(tag);
		return lead;
	});
	const used = parts.filter((p) => p.include.length || p.exclude.length);
	// Without terms, OR and AND are words like any other.
	const text = (terms ? rest : query).replace(/\s+/g, ' ').trim();
	return {
		include: used.flatMap((p) => p.include),
		exclude: used.flatMap((p) => p.exclude),
		text,
		any: used.length > 1 ? used : undefined
	};
}

/** Whether an item with `tags` passes the query's tag terms. */
export function matchesTagQuery(q: TagQuery, tags: readonly string[] | undefined | null): boolean {
	const pass = (p: { include: string[]; exclude: string[] }) => p.include.every((t) => hasTag(tags, t)) && !p.exclude.some((t) => hasTag(tags, t));
	return q.any ? q.any.some(pass) : pass(q);
}

/** Rename a tag in a list (keeps its place); a list that has the new name
 *  already just loses the old one. */
export function renameIn(tags: readonly string[], from: string, to: string): string[] {
	const out: string[] = [];
	for (const t of tags) out.push(tagKey(t) === tagKey(from) ? to : t);
	return uniqueTags(out);
}

export function removeFrom(tags: readonly string[], tag: string): string[] {
	return tags.filter((t) => tagKey(t) !== tagKey(tag));
}

const NAMED: Record<string, string> = {
	red: '#ef4444',
	orange: '#f97316',
	amber: '#f59e0b',
	yellow: '#d4b106',
	lime: '#65a30d',
	green: '#22c55e',
	teal: '#14b8a6',
	cyan: '#06b6d4',
	blue: '#3b82f6',
	indigo: '#6366f1',
	purple: '#a855f7',
	pink: '#ec4899',
	brown: '#a16207',
	grey: '#94a3b8'
};

/** A stored colour as CSS; undefined for none or one this version does
 *  not know. */
export function tagColorCss(color: string | null | undefined): string | undefined {
	if (!color) return undefined;
	if (/^#[0-9a-f]{6}$/i.test(color)) return color;
	return NAMED[color];
}

/** Every tag in use across items, by name, with how many items carry it. */
export function countTags(lists: readonly (readonly string[] | undefined | null)[]): { name: string; count: number }[] {
	const map = new Map<string, { name: string; count: number }>();
	for (const tags of lists) {
		for (const t of uniqueTags(tags ?? [])) {
			const e = map.get(tagKey(t));
			if (e) e.count++;
			else map.set(tagKey(t), { name: t, count: 1 });
		}
	}
	return [...map.values()].sort((a, b) => a.name.localeCompare(b.name));
}
