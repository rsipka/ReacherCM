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
	terms: SearchTerm[];
	/** What is left to search for as text. */
	text: string;
}

const TERM = /(^|\s)(-?)(tag|type|folder|is):(?:"([^"]*)"?|(\S+))/gi;

/** Splits the `key:value` terms out of a search. A value with spaces is
 *  written in quotes: tag:"web servers". */
export function parseSearch(query: string): ParsedSearch {
	const terms: SearchTerm[] = [];
	const rest = query.replace(TERM, (_m, lead: string, neg: string, key: string, quoted?: string, bare?: string) => {
		const value = (quoted ?? bare ?? '').trim();
		if (value) terms.push({ key: key.toLowerCase() as SearchKey, value, neg: !!neg });
		return lead;
	});
	return { terms, text: rest.replace(/\s+/g, ' ').trim() };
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
