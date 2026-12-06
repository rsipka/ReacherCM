/**
 * The Sessions search: `key:value` terms (tag:, type:, folder:, is:, each
 * also as -key: for "not"), the rest searched as text, and the suggestions
 * offered for the word being typed.
 *
 * Pure rules, with no state, so scripts/search-query-test.mjs runs them as
 * they are.
 */

export type SearchKey = 'tag' | 'type' | 'folder' | 'is';
export const SEARCH_KEYS: SearchKey[] = ['tag', 'type', 'folder', 'is'];
/** The values `is:` knows. */
export const IS_VALUES = ['favorite', 'open', 'connected'] as const;

export interface SearchTerm {
	key: SearchKey;
	value: string;
	/** Written -key:value: items that match are left out. */
	neg: boolean;
}

export interface ParsedSearch {
	/** Every term, in order. */
	terms: SearchTerm[];
	/** The terms split at OR: a session passes when every term of any one
	 *  group holds. Without OR, one group of all terms. */
	groups: SearchTerm[][];
	/** What is left to search for as text. */
	text: string;
}

const TERM = /(^|\s)(?:(-?)(tag|type|folder|is):(?:"([^"]*)"?|(\S+))|(OR|AND)(?=\s|$))/gi;

/**
 * Splits the `key:value` terms out of a search. A value with spaces is
 * written in quotes: tag:"web servers". Terms side by side must all hold
 * (AND, which may also be written); OR between them is enough for either,
 * AND binding first: `tag:prod AND tag:debian OR tag:lab`. OR and AND count
 * only in capitals and only in a search with terms; elsewhere they are
 * words to search for.
 */
export function parseSearch(query: string): ParsedSearch {
	const terms: SearchTerm[] = [];
	const groups: SearchTerm[][] = [[]];
	const rest = query.replace(TERM, (m: string, lead: string, neg?: string, key?: string, quoted?: string, bare?: string, op?: string) => {
		if (op) {
			if (op !== 'OR' && op !== 'AND') return m;
			if (op === 'OR' && groups.at(-1)!.length) groups.push([]);
			return lead;
		}
		if (!key) return m;
		const value = (quoted ?? bare ?? '').trim();
		if (value) {
			const term = { key: key.toLowerCase() as SearchKey, value, neg: !!neg };
			terms.push(term);
			groups.at(-1)!.push(term);
		}
		return lead;
	});
	// OR and AND with no term about are text.
	const text = (terms.length ? rest : query.replace(TERM, (m, lead: string, _n, key?: string) => (key ? lead : m))).replace(/\s+/g, ' ').trim();
	return { terms, groups: groups.filter((g) => g.length), text };
}

/** A value as written in a term: quoted when it has spaces or quotes. */
export function quoteValue(value: string): string {
	return /[\s"]/.test(value) ? `"${value.replace(/"/g, '')}"` : value;
}

// ---- Suggestions -------------------------------------------------------------

/** The word the caret is in: where it starts and ends, and what it says. */
export interface Token {
	start: number;
	end: number;
	text: string;
}

/** The word around `caret`, a quoted value counting as one word. */
export function tokenAt(query: string, caret: number): Token {
	let start = 0;
	let inQuote = false;
	for (let i = 0; i < caret; i++) {
		const ch = query[i];
		if (ch === '"') inQuote = !inQuote;
		else if (/\s/.test(ch) && !inQuote) start = i + 1;
	}
	let end = caret;
	while (end < query.length && (inQuote || !/\s/.test(query[end]))) {
		if (query[end] === '"') inQuote = !inQuote;
		end++;
	}
	return { start, end, text: query.slice(start, caret) };
}

export interface ValueChoice {
	value: string;
	/** Shown instead of the value (a session type's name). */
	label?: string;
	/** How many sessions have it; 0 or unset: not shown. */
	count?: number;
}

/** What the list has to offer for each key. */
export interface SuggestContext {
	tags: ValueChoice[];
	types: ValueChoice[];
	folders: ValueChoice[];
	is: ValueChoice[];
}

export type Suggestion =
	| { kind: 'key'; key: SearchKey; neg: boolean; insert: string }
	| { kind: 'value'; key: SearchKey; neg: boolean; value: string; label?: string; count?: number; insert: string };

/** The most offered at once. */
export const MAX_SUGGESTIONS = 8;

/**
 * Suggestions for the word at the caret: the keys once two letters of one
 * are typed (or "-" and one), and the known values once a key and its colon
 * are. `insert` is what replaces the word.
 */
export function suggest(query: string, caret: number, ctx: SuggestContext, exclude: readonly SearchTerm[] = []): { token: Token; items: Suggestion[] } {
	const token = tokenAt(query, caret);
	const m = /^(-?)([a-z]+):(.*)$/i.exec(token.text);
	if (m && (SEARCH_KEYS as string[]).includes(m[2].toLowerCase())) {
		const neg = m[1] === '-';
		const key = m[2].toLowerCase() as SearchKey;
		const typed = m[3].replace(/^"/, '').replace(/"$/, '').trim().toLowerCase();
		const taken = new Set(exclude.filter((x) => x.key === key).map((x) => x.value.toLowerCase()));
		const starts: ValueChoice[] = [];
		const contains: ValueChoice[] = [];
		for (const c of choicesFor(ctx, key)) {
			const v = c.value.toLowerCase();
			const l = (c.label ?? '').toLowerCase();
			if (taken.has(v)) continue;
			if (!typed || v.startsWith(typed) || l.startsWith(typed)) starts.push(c);
			else if (v.includes(typed) || l.includes(typed)) contains.push(c);
		}
		const found = [...starts, ...contains];
		// The one value left, typed in full: nothing more to offer.
		if (found.length === 1 && found[0].value.toLowerCase() === typed) return { token, items: [] };
		const items = found
			.slice(0, MAX_SUGGESTIONS)
			.map((c): Suggestion => ({
				kind: 'value',
				key,
				neg,
				value: c.value,
				label: c.label,
				count: c.count,
				insert: `${neg ? '-' : ''}${key}:${quoteValue(c.value)}`
			}));
		return { token, items };
	}
	const w = /^(-?)([a-z]*)$/i.exec(token.text);
	if (!w || w[2].length < (w[1] ? 1 : 2)) return { token, items: [] };
	const neg = w[1] === '-';
	const typed = w[2].toLowerCase();
	const items = SEARCH_KEYS.filter((k) => k.startsWith(typed) && choicesFor(ctx, k).length > 0).map(
		(key): Suggestion => ({ kind: 'key', key, neg, insert: `${neg ? '-' : ''}${key}:` })
	);
	return { token, items };
}

/** Every key, for the list shown on demand (Ctrl+Space or ↓ in an empty field). */
export function allKeys(ctx: SuggestContext): Suggestion[] {
	return SEARCH_KEYS.filter((k) => choicesFor(ctx, k).length > 0).map((key) => ({ kind: 'key', key, neg: false, insert: `${key}:` }));
}

function choicesFor(ctx: SuggestContext, key: SearchKey): ValueChoice[] {
	return key === 'tag' ? ctx.tags : key === 'type' ? ctx.types : key === 'folder' ? ctx.folders : ctx.is;
}

/**
 * The search with the word at the token replaced by `insert`, and where the
 * caret goes. A finished value gets a space after it, so the next word can
 * start; a key keeps the caret after its colon, for its value.
 */
export function applySuggestion(query: string, token: Token, s: Suggestion): { query: string; caret: number } {
	const before = query.slice(0, token.start);
	const after = query.slice(token.end);
	if (s.kind === 'key') return { query: before + s.insert + after, caret: before.length + s.insert.length };
	const insert = /^\s/.test(after) ? s.insert : s.insert + ' ';
	return { query: before + insert + after, caret: before.length + s.insert.length + 1 };
}

// ---- Matching sessions ----------------------------------------------------------

/** What a term needs to know about a session. */
export interface TermSession {
	id: string;
	kind?: string | null;
	tags?: readonly string[] | null;
	folder_id?: string | null;
	favorite?: boolean | null;
}

export interface TermWorld {
	/** Folders by id, to walk from a session's folder up to the top. */
	folders: ReadonlyMap<string, { name: string; parent_id: string | null }>;
	/** Sessions with a tab open, and whether one is connected. */
	tabs: ReadonlyMap<string, { connected: boolean }>;
}

/** Session types as people write them; the id is what type: takes. */
export const SESSION_TYPES: { id: string; label: string }[] = [
	{ id: 'ssh', label: 'SSH' },
	{ id: 'rdp', label: 'RDP' },
	{ id: 'vnc', label: 'VNC' },
	{ id: 'spice', label: 'SPICE' },
	{ id: 'telnet', label: 'Telnet' },
	{ id: 'serial', label: 'Serial' },
	{ id: 'wsl', label: 'WSL' },
	{ id: 'winbox', label: 'WinBox' },
	{ id: 'web', label: 'Web' },
	{ id: 'ftp', label: 'FTP' },
	{ id: 'bmc', label: 'BMC' },
	{ id: 'proxmox', label: 'Proxmox' },
	{ id: 'mqtt', label: 'MQTT' },
	{ id: 's3', label: 'S3' }
];

/** Whether a session has what one term asks for (not counting its "-"). */
export function matchesTerm(s: TermSession, term: SearchTerm, world: TermWorld): boolean {
	const v = term.value.trim().toLowerCase();
	switch (term.key) {
		case 'tag':
			return (s.tags ?? []).some((t) => t.trim().toLowerCase() === v);
		case 'type': {
			const kind = s.kind ?? 'ssh';
			return kind === v || SESSION_TYPES.find((k) => k.id === kind)?.label.toLowerCase() === v;
		}
		case 'folder': {
			// The folder it is in or any folder above it, by name.
			const seen = new Set<string>();
			for (let id = s.folder_id ?? null; id && !seen.has(id); id = world.folders.get(id)?.parent_id ?? null) {
				seen.add(id);
				if (world.folders.get(id)?.name.trim().toLowerCase() === v) return true;
			}
			return false;
		}
		case 'is':
			if (v === 'favorite' || v === 'fav') return !!s.favorite;
			if (v === 'open') return world.tabs.has(s.id);
			if (v === 'connected') return world.tabs.get(s.id)?.connected ?? false;
			return false;
	}
}

/** Whether a session passes every term ("-" ones turned round). */
export function matchesTerms(s: TermSession, terms: readonly SearchTerm[], world: TermWorld): boolean {
	return terms.every((term) => matchesTerm(s, term, world) !== term.neg);
}

/** Whether a session passes a search's terms: every term of any one of
 *  its OR groups. A search with no terms passes everything. */
export function matchesSearch(s: TermSession, parsed: Pick<ParsedSearch, 'groups'>, world: TermWorld): boolean {
	return parsed.groups.length === 0 || parsed.groups.some((g) => matchesTerms(s, g, world));
}

/**
 * What to offer for each key, from the sessions on view: tags (known ones
 * first, as given), the types they use, folder names, and is: values, each
 * with how many sessions have it.
 */
export function buildSuggestContext(
	sessions: readonly TermSession[],
	world: TermWorld,
	knownTags: readonly string[],
	folderNames: readonly string[],
	isLabels: Record<(typeof IS_VALUES)[number], string>
): SuggestContext {
	const count = (term: SearchTerm) => sessions.filter((s) => matchesTerm(s, term, world)).length;
	const kinds = SESSION_TYPES.filter((k) => sessions.some((s) => (s.kind ?? 'ssh') === k.id));
	const seen = new Set<string>();
	const folders = [...folderNames]
		.filter((n) => {
			const k = n.trim().toLowerCase();
			if (!k || seen.has(k)) return false;
			seen.add(k);
			return true;
		})
		.sort((a, b) => a.localeCompare(b));
	return {
		tags: knownTags.map((value) => ({ value, count: count({ key: 'tag', value, neg: false }) })),
		types: kinds.map((k) => ({ value: k.id, label: k.label, count: count({ key: 'type', value: k.id, neg: false }) })),
		folders: folders.map((value) => ({ value })),
		is: IS_VALUES.map((value) => ({ value, label: isLabels[value], count: count({ key: 'is', value, neg: false }) }))
	};
}
