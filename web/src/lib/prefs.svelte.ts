// The account's synced preferences (Sync's /api/v1/preferences, the same
// ones every app device follows) that make sense in a browser: language,
// light or dark, and how terminals look. Read after unlock; a change made
// here is written back with the revision it was read at, so a newer one
// from another device is never overwritten unseen.

import { api } from './auth';
import { loadLocale } from '../../../src/lib/i18n';
import { LANGUAGES } from '../../../src/lib/i18n/languages';
import { scrollbackLines } from '#lib/terminal/scrollback.js';
import type { ITheme } from '@xterm/xterm';

export type Theme = 'dark' | 'light' | 'system';
export type CursorStyle = 'block' | 'underline' | 'bar';

export interface Prefs {
	locale: string | null;
	theme: Theme;
	terminalThemeId: string;
	fontFamily: string;
	fontSize: number;
	cursorStyle: CursorStyle;
	cursorBlink: boolean;
	scrollback: number;
	/** Where tab colours come from (the app's Tab colours setting). */
	tabColors: 'off' | 'set' | 'folder-icons' | 'tags';
	/** The phone key row's keys, in order (null: the default row). */
	barKeys: string[] | null;
	/** When the key row shows: on phones and tablets, always or never. */
	barShow: 'auto' | 'always' | 'never';
}

const DEFAULTS: Prefs = {
	locale: null,
	theme: 'system',
	terminalThemeId: '',
	fontFamily: 'monospace',
	fontSize: 14,
	cursorStyle: 'block',
	cursorBlink: true,
	scrollback: 0,
	tabColors: 'folder-icons',
	barKeys: null,
	barShow: 'auto'
};

/** The preferences in use; terminals follow changes live. */
export const prefs: Prefs = $state({ ...DEFAULTS });
/** The terminal colours of `prefs.terminalThemeId`, when the page has them. */
export const palette = $state<{ theme: ITheme | null }>({ theme: null });

let revision = 0;
/** Whether the server's copy was read (else nothing is written). */
let loaded = false;

const PATH = '/api/v1/preferences';

function decode(values: Record<string, string>): Prefs {
	const out: Prefs = { ...DEFAULTS };
	const shipped = new Set(LANGUAGES.map((l) => l.code));
	if (shipped.has(values.locale)) out.locale = values.locale;
	if (['dark', 'light', 'system'].includes(values.theme)) out.theme = values.theme as Theme;
	if (typeof values.terminalThemeId === 'string') out.terminalThemeId = values.terminalThemeId;
	if (values.fontFamily) out.fontFamily = values.fontFamily;
	const size = Number(values.fontSize);
	if (Number.isInteger(size) && size >= 8 && size <= 32) out.fontSize = size;
	if (['block', 'underline', 'bar'].includes(values.terminalCursorStyle)) out.cursorStyle = values.terminalCursorStyle as CursorStyle;
	if (values.terminalCursorBlink === 'true' || values.terminalCursorBlink === 'false') out.cursorBlink = values.terminalCursorBlink === 'true';
	const lines = Number(values.terminalScrollback);
	if (Number.isSafeInteger(lines) && lines >= 0) out.scrollback = lines;
	if (['off', 'set', 'folder-icons', 'tags'].includes(values.tabColors)) out.tabColors = values.tabColors as Prefs['tabColors'];
	try {
		const keys = values.mobileBarKeys ? JSON.parse(values.mobileBarKeys) : null;
		if (Array.isArray(keys)) out.barKeys = keys.filter((k: unknown): k is string => typeof k === 'string');
	} catch {
		/* the default row */
	}
	if (['auto', 'always', 'never'].includes(values.mobileBarShow)) out.barShow = values.mobileBarShow as Prefs['barShow'];
	return out;
}

/** Read the account's preferences and apply them. Failing is fine: the
 *  page keeps its defaults. */
export async function loadPrefs(): Promise<void> {
	try {
		const response = await api(PATH);
		if (!response.ok) return;
		const body = await response.json();
		revision = typeof body?.revision === 'number' ? body.revision : 0;
		loaded = true;
		await apply(decode(body?.values ?? {}));
	} catch {
		/* offline or an older server: defaults */
	}
}

async function apply(next: Prefs) {
	const language = next.locale !== prefs.locale && next.locale ? next.locale : null;
	Object.assign(prefs, next);
	document.documentElement.dataset.theme = next.theme === 'system' ? '' : next.theme;
	if (!next.theme || next.theme === 'system') delete document.documentElement.dataset.theme;
	if (language) {
		await loadLocale(language).catch(() => {});
		document.documentElement.lang = language;
	}
	palette.theme = await terminalPalette(next.terminalThemeId);
}

/** A bundled scheme's colours (`scheme:<name>`). The app's own themes and
 *  the user's custom ones are not in the page: those keep the default. */
async function terminalPalette(id: string): Promise<ITheme | null> {
	if (!id.startsWith('scheme:')) return null;
	try {
		const [{ default: schemes }, { unpackPalette }] = await Promise.all([
			import('#lib/data/terminal-schemes.json'),
			import('#lib/terminal/color-schemes.js')
		]);
		const found = (schemes.schemes as [string, string][]).find(([name]) => name === id.slice(7));
		return found ? (unpackPalette(found[1]) as ITheme) : null;
	} catch {
		return null;
	}
}

export class PrefsError extends Error {}

/** Save changes; on a conflict, read the newer copy and try once more. */
export async function savePrefs(changes: Partial<Prefs>): Promise<void> {
	if (!loaded) throw new PrefsError('web.prefs_unavailable');
	const wire: Record<string, string | null> = {};
	if ('locale' in changes) wire.locale = changes.locale ?? null;
	if (changes.theme) wire.theme = changes.theme;
	if (changes.fontFamily !== undefined) wire.fontFamily = changes.fontFamily;
	if (changes.fontSize !== undefined) wire.fontSize = String(changes.fontSize);
	if (changes.cursorStyle) wire.terminalCursorStyle = changes.cursorStyle;
	if (changes.cursorBlink !== undefined) wire.terminalCursorBlink = String(changes.cursorBlink);
	if (changes.scrollback !== undefined) wire.terminalScrollback = String(changes.scrollback);
	for (let attempt = 0; attempt < 2; attempt++) {
		const response = await api(PATH, {
			method: 'PATCH',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ revision, changes: wire })
		});
		const body = await response.json().catch(() => null);
		if (response.ok) {
			revision = body?.revision ?? revision;
			await apply(decode(body?.values ?? {}));
			return;
		}
		if (response.status === 409 && body) {
			revision = body.revision ?? revision;
			continue;
		}
		throw new PrefsError('web.prefs_failed');
	}
	throw new PrefsError('web.prefs_failed');
}

/** Forget the account's choices (lock): back to the page's defaults. */
export function resetPrefs() {
	loaded = false;
	revision = 0;
	Object.assign(prefs, DEFAULTS);
	palette.theme = null;
	delete document.documentElement.dataset.theme;
}

/** xterm.js options for the current preferences. */
export function terminalOptions(phone: boolean) {
	const family = prefs.fontFamily && prefs.fontFamily !== 'monospace' ? `${cssFamily(prefs.fontFamily)}, ui-monospace, Menlo, Consolas, monospace` : 'ui-monospace, Menlo, Consolas, monospace';
	return {
		fontFamily: family,
		fontSize: prefs.fontSize,
		cursorStyle: prefs.cursorStyle,
		cursorBlink: prefs.cursorBlink,
		scrollback: scrollbackLines(prefs.scrollback, phone),
		...(palette.theme ? { theme: palette.theme } : {})
	};
}

/** A font name as CSS: quoted unless it is a generic family or a list. */
function cssFamily(name: string): string {
	if (name.includes(',') || /^(monospace|ui-monospace|serif|sans-serif)$/.test(name)) return name;
	return `"${name.replace(/["\\]/g, '')}"`;
}
