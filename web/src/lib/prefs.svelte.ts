// The account's synced preferences (Sync's /api/v1/preferences, the same
// ones every app device follows) that make sense in a browser: language,
// light or dark, how terminals look, and when the page locks. Read after unlock; a change made
// here is written back with the revision it was read at, so a newer one
// from another device is never overwritten unseen.

import { api } from './auth';
import { cancelHistoryRuns } from './history-runs.ts';
import { loadLocale } from '../../../src/lib/i18n';
import { LANGUAGES } from '../../../src/lib/i18n/languages';
import { scrollbackLines } from '#lib/terminal/scrollback.js';
import { DEFAULT_WORD_SEPARATORS, rightClickMode, wordSeparator, type RightClickMode } from '#lib/terminal/mouse.js';
import { loadTermThemes, terminalPalette } from './term-theme.svelte';

export type Theme = 'dark' | 'light' | 'system';
export type CursorStyle = 'block' | 'underline' | 'bar';

export interface Prefs {
	compactLayout: boolean;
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
	/** The app theme (its terminal colours are the default ones). */
	themeId: string;
	themeLight: string;
	themeDark: string;
	/** Line numbers and times left of terminals; phones hide them unless gutterPhones. */
	lineNumbers: boolean;
	timestamps: boolean;
	gutterPhones: boolean;
	/** Session logging (kept in the page here, saved as a download). */
	logMode: LogMode;
	logName: string;
	logHeader: boolean;
	/** The app masks secrets in its text logs; the browser can't, so it then logs only when asked. */
	logMask: boolean;
	/** The app's history (Settings > Sessions > History): what it records,
	 *  whether it syncs, the command picker and its server history, and the
	 *  user's own secret patterns. */
	historyMode: 'off' | 'commands' | 'output';
	historySync: boolean;
	picker: 'cursor' | 'center' | 'off';
	pickerServer: boolean;
	historyPatterns: string[];
	historyPatternsKnown: boolean;
	/** RDP: the graphics pipeline (the app's setting of that name). */
	rdpGraphicsPipeline: boolean;
	/** RDP: its newer picture formats (off: announced as a thin client). */
	rdpNewGraphicsFormats: boolean;
	/** Auto-lock: minutes without use (0: Never, which a browser caps at 60). */
	autoLockMinutes: number;
	/** Lock when the page is hidden (another tab, the app in the background). */
	lockWhenHidden: boolean;
	/** A mouse click picks a session in the list, a double click opens it
	 *  (the app's Open sessions with a double click). */
	doubleClickToOpen: boolean;
	closeTabOnExit: boolean;
	serverMonitoring: boolean;
	/** Ask the saved credentials' key passphrases right after unlock and
	 *  keep them until the page locks (Unlock credential keys at start). */
	unlockKeysAtStart: boolean;
	/** The terminal's mouse, as the app's Settings > Input: what a right
	 *  click does, copy on select, middle-click paste, where a double
	 *  click's word ends. */
	rightClick: RightClickMode;
	copyOnSelect: boolean;
	middleClickPaste: boolean;
	wordSeparators: string;
}

export type LogMode = 'off' | 'printable' | 'all';

const DEFAULTS: Prefs = {
	compactLayout: false,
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
	barShow: 'auto',
	themeId: '',
	themeLight: '',
	themeDark: '',
	lineNumbers: false,
	timestamps: false,
	gutterPhones: false,
	logMode: 'off',
	logName: '',
	logHeader: true,
	logMask: false,
	historyMode: 'off',
	historySync: false,
	picker: 'cursor',
	pickerServer: true,
	historyPatterns: [],
	historyPatternsKnown: false,
	rdpGraphicsPipeline: false,
	rdpNewGraphicsFormats: true,
	// Unset on the account: the web app's own default.
	autoLockMinutes: 15,
	lockWhenHidden: false,
	doubleClickToOpen: true,
	closeTabOnExit: true,
	serverMonitoring: true,
	unlockKeysAtStart: false,
	rightClick: 'menu',
	copyOnSelect: false,
	middleClickPaste: true,
	wordSeparators: DEFAULT_WORD_SEPARATORS
};

/** The preferences in use; terminals follow changes live. */
export const prefs: Prefs = $state({ ...DEFAULTS });

let revision = 0;
/** Whether the server's copy was read (else nothing is written). */
let loaded = false;
let syncCompact = false;
const COMPACT_KEY = 'reachercm-web-compact-layout';

function localCompact(): boolean {
	try {
		return localStorage.getItem(COMPACT_KEY) === 'true';
	} catch {
		return false;
	}
}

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
	for (const key of ['themeId', 'themeLight', 'themeDark'] as const) if (typeof values[key] === 'string') out[key] = values[key];
	const flag = (value: string | undefined, fallback: boolean) => (value === 'true' ? true : value === 'false' ? false : fallback);
	out.compactLayout = flag(values.compactLayout, false);
	out.lineNumbers = flag(values.terminalLineNumbers, false);
	out.timestamps = flag(values.terminalTimestamps, false);
	out.gutterPhones = flag(values.terminalGutterPhones, false);
	if (['off', 'printable', 'all'].includes(values.sessionLogMode)) out.logMode = values.sessionLogMode as LogMode;
	if (typeof values.sessionLogName === 'string') out.logName = values.sessionLogName;
	out.logHeader = flag(values.sessionLogHeader, true);
	out.logMask = flag(values.sessionLogMaskSecrets, false);
	if (['off', 'commands', 'output'].includes(values.historyMode)) out.historyMode = values.historyMode as Prefs['historyMode'];
	out.historySync = flag(values.historySync, false);
	if (['cursor', 'center', 'off'].includes(values.commandPicker)) out.picker = values.commandPicker as Prefs['picker'];
	out.pickerServer = flag(values.commandPickerServer, true);
	out.historyPatternsKnown = typeof values.historyPatterns === 'string';
	if (typeof values.historyPatterns === 'string') out.historyPatterns = values.historyPatterns.split('\n').map((p) => p.trim()).filter(Boolean);
	if (values.rdpGraphicsPipeline === 'true' || values.rdpGraphicsPipeline === 'false') out.rdpGraphicsPipeline = values.rdpGraphicsPipeline === 'true';
	if (values.rdpNewGraphicsFormats === 'true' || values.rdpNewGraphicsFormats === 'false') out.rdpNewGraphicsFormats = values.rdpNewGraphicsFormats === 'true';
	const lockMinutes = Number(values.autoLockMinutes);
	if (values.autoLockMinutes && Number.isInteger(lockMinutes) && lockMinutes >= 0 && lockMinutes <= 60) out.autoLockMinutes = lockMinutes;
	out.lockWhenHidden = flag(values.lockWhenHidden, false);
	out.doubleClickToOpen = flag(values.doubleClickToOpen, DEFAULTS.doubleClickToOpen);
	out.closeTabOnExit = flag(values.closeTabOnExit, DEFAULTS.closeTabOnExit);
	out.serverMonitoring = flag(values.serverMonitoring, DEFAULTS.serverMonitoring);
	out.unlockKeysAtStart = flag(values.unlockKeysAtStart, false);
	out.rightClick = rightClickMode(values.terminalRightClick);
	out.copyOnSelect = flag(values.terminalCopyOnSelect, false);
	out.middleClickPaste = flag(values.terminalMiddleClickPaste, true);
	if (typeof values.terminalWordSeparators === 'string') out.wordSeparators = values.terminalWordSeparators;
	return out;
}

/** The account's preferences as read, not applied yet. */
export interface FetchedPrefs {
	syncCompact: boolean;
	revision: number;
	values: Prefs;
}

/** Read the account's preferences without applying them (null: offline or
 *  an older server, so the page keeps its defaults). */
export async function fetchPrefs(): Promise<FetchedPrefs | null> {
	void loadTermThemes();
	try {
		const response = await api(PATH);
		if (!response.ok) return null;
		const body = await response.json();
		const syncCompact = Array.isArray(body?.supported) ? body.supported.includes('compactLayout') : body?.values?.compactLayout !== undefined;
		return { syncCompact, revision: typeof body?.revision === 'number' ? body.revision : 0, values: decode(body?.values ?? {}) };
	} catch {
		return null;
	}
}

/** Apply what fetchPrefs read; later saves start from its revision. */
export async function usePrefs(fetched: FetchedPrefs | null): Promise<void> {
	syncCompact = fetched?.syncCompact ?? false;
	if (!fetched) {
		prefs.compactLayout = localCompact();
		return;
	}
	revision = fetched.revision;
	loaded = true;
	await apply(syncCompact ? fetched.values : { ...fetched.values, compactLayout: localCompact() });
}

async function apply(next: Prefs) {
	const language = next.locale !== prefs.locale && next.locale ? next.locale : null;
	if (prefs.historyMode !== next.historyMode || prefs.historySync !== next.historySync ||
		prefs.historyPatternsKnown !== next.historyPatternsKnown ||
		JSON.stringify(prefs.historyPatterns) !== JSON.stringify(next.historyPatterns)) cancelHistoryRuns();
	Object.assign(prefs, next);
	document.documentElement.dataset.theme = next.theme === 'system' ? '' : next.theme;
	if (!next.theme || next.theme === 'system') delete document.documentElement.dataset.theme;
	if (language) {
		await loadLocale(language).catch(() => {});
		document.documentElement.lang = language;
	}
	await loadTermThemes();
}

export class PrefsError extends Error {}

/** Save changes; on a conflict, read the newer copy and try once more. */
export async function savePrefs(changes: Partial<Prefs>): Promise<void> {
	const compact = changes.compactLayout;
	const wire: Record<string, string | null> = {};
	if (syncCompact && compact !== undefined) wire.compactLayout = String(compact);
	if ('locale' in changes) wire.locale = changes.locale ?? null;
	if (changes.theme) wire.theme = changes.theme;
	if (changes.fontFamily !== undefined) wire.fontFamily = changes.fontFamily;
	if (changes.fontSize !== undefined) wire.fontSize = String(changes.fontSize);
	if (changes.cursorStyle) wire.terminalCursorStyle = changes.cursorStyle;
	if (changes.cursorBlink !== undefined) wire.terminalCursorBlink = String(changes.cursorBlink);
	if (changes.scrollback !== undefined) wire.terminalScrollback = String(changes.scrollback);
	if (changes.terminalThemeId !== undefined) wire.terminalThemeId = changes.terminalThemeId;
	if (changes.lineNumbers !== undefined) wire.terminalLineNumbers = String(changes.lineNumbers);
	if (changes.timestamps !== undefined) wire.terminalTimestamps = String(changes.timestamps);
	if (changes.gutterPhones !== undefined) wire.terminalGutterPhones = String(changes.gutterPhones);
	if (changes.logMode !== undefined) wire.sessionLogMode = changes.logMode;
	if (changes.rdpGraphicsPipeline !== undefined) wire.rdpGraphicsPipeline = String(changes.rdpGraphicsPipeline);
	if (changes.rdpNewGraphicsFormats !== undefined) wire.rdpNewGraphicsFormats = String(changes.rdpNewGraphicsFormats);
	if (changes.autoLockMinutes !== undefined) wire.autoLockMinutes = String(changes.autoLockMinutes);
	if (changes.lockWhenHidden !== undefined) wire.lockWhenHidden = String(changes.lockWhenHidden);
	if (changes.doubleClickToOpen !== undefined) wire.doubleClickToOpen = String(changes.doubleClickToOpen);
	if (changes.closeTabOnExit !== undefined) wire.closeTabOnExit = String(changes.closeTabOnExit);
	if (changes.serverMonitoring !== undefined) wire.serverMonitoring = String(changes.serverMonitoring);
	if (changes.unlockKeysAtStart !== undefined) wire.unlockKeysAtStart = String(changes.unlockKeysAtStart);
	if (changes.rightClick !== undefined) wire.terminalRightClick = changes.rightClick;
	if (changes.copyOnSelect !== undefined) wire.terminalCopyOnSelect = String(changes.copyOnSelect);
	if (changes.middleClickPaste !== undefined) wire.terminalMiddleClickPaste = String(changes.middleClickPaste);
	if (changes.wordSeparators !== undefined) wire.terminalWordSeparators = changes.wordSeparators;
	function saveLocalCompact() {
		if (syncCompact || compact === undefined) return;
		try {
			localStorage.setItem(COMPACT_KEY, String(compact));
		} catch {
			// Browser storage is unavailable; still apply the choice for this unlock.
		}
		prefs.compactLayout = compact;
	}
	if (Object.keys(wire).length === 0) {
		saveLocalCompact();
		return;
	}
	if (!loaded) throw new PrefsError('web.prefs_unavailable');
	for (let attempt = 0; attempt < 2; attempt++) {
		const response = await api(PATH, {
			method: 'PATCH',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ revision, changes: wire })
		});
		const body = await response.json().catch(() => null);
		if (response.ok) {
			revision = body?.revision ?? revision;
			const next = decode(body?.values ?? {});
			if (!syncCompact) next.compactLayout = prefs.compactLayout;
			await apply(next);
			saveLocalCompact();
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
	syncCompact = false;
	revision = 0;
	Object.assign(prefs, DEFAULTS);
	delete document.documentElement.dataset.theme;
}

/** The terminal colours for a session's own theme (none: the defaults). */
export function sessionPalette(sessionTheme?: string | null) {
	return terminalPalette(sessionTheme, prefs.terminalThemeId, prefs);
}

/** xterm.js options for the current preferences. */
export function terminalOptions(phone: boolean, sessionTheme?: string | null) {
	const theme = sessionPalette(sessionTheme);
	const family = prefs.fontFamily && prefs.fontFamily !== 'monospace' ? `${cssFamily(prefs.fontFamily)}, ui-monospace, Menlo, Consolas, monospace` : 'ui-monospace, Menlo, Consolas, monospace';
	return {
		fontFamily: family,
		fontSize: prefs.fontSize,
		cursorStyle: prefs.cursorStyle,
		cursorBlink: prefs.cursorBlink,
		scrollback: scrollbackLines(prefs.scrollback, phone),
		wordSeparator: wordSeparator(prefs.wordSeparators),
		...(theme ? { theme } : {})
	};
}

/** A font name as CSS: quoted unless it is a generic family or a list. */
function cssFamily(name: string): string {
	if (name.includes(',') || /^(monospace|ui-monospace|serif|sans-serif)$/.test(name)) return name;
	return `"${name.replace(/["\\]/g, '')}"`;
}
