// Terminal colours, as the app picks them (src/lib/state/terminal-themes):
// the session's own theme, else the account's default terminal theme
// (terminalThemeId), else the terminal palette of the app theme in use.
// Ids are `app:<theme id>` (an app theme's palette) and `scheme:<name>`
// (a bundled iTerm2 scheme). The person's own themes (`custom:`) live in
// the app's settings vault, which the browser does not read: a session
// that names one gets the default here.

import type { ITheme } from '@xterm/xterm';
import type { Theme, TerminalPalette } from '#lib/state/theme.svelte.js';

export interface TermTheme {
	id: string;
	name: string;
	kind: 'app' | 'scheme';
	palette: TerminalPalette;
	light: boolean;
}

/** What picks the app theme (the synced theme, themeId and the System pair). */
export interface AppThemeChoice {
	theme: 'dark' | 'light' | 'system';
	themeId: string;
	themeLight: string;
	themeDark: string;
}

interface Loaded {
	list: TermTheme[];
	builtIn: Theme[];
	light: Theme;
	dark: Theme;
	resolve: typeof import('#lib/themes/resolve.js').resolveTheme;
}

/** Filled once the theme lists have loaded (they are a separate chunk). */
const state = $state<{ loaded: Loaded | null; dark: boolean }>({
	loaded: null,
	dark: typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)').matches : true
});

if (typeof matchMedia === 'function') {
	matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => (state.dark = e.matches));
}

let loading: Promise<void> | null = null;

/** Load the bundled app themes and schemes (once). */
export function loadTermThemes(): Promise<void> {
	loading ??= (async () => {
		const [{ BUILT_IN, DARK, LIGHT }, { default: schemes }, { unpackPalette, isLightPalette }, { resolveTheme }] = await Promise.all([
			import('#lib/state/theme.svelte.js'),
			import('#lib/data/terminal-schemes.json'),
			import('#lib/terminal/color-schemes.js'),
			import('#lib/themes/resolve.js')
		]);
		const list: TermTheme[] = [
			...BUILT_IN.map((t) => ({ id: `app:${t.id}`, name: t.name, kind: 'app' as const, palette: t.terminal, light: t.appearance === 'light' })),
			...(schemes.schemes as [string, string][]).flatMap(([name, packed]) => {
				try {
					const palette = unpackPalette(packed);
					return [{ id: `scheme:${name}`, name, kind: 'scheme' as const, palette, light: isLightPalette(palette) }];
				} catch {
					return [];
				}
			})
		];
		state.loaded = { list, builtIn: BUILT_IN, light: LIGHT, dark: DARK, resolve: resolveTheme };
	})().catch(() => {
		loading = null;
	});
	return loading;
}

/** Every terminal theme the page knows (empty until loaded). */
export function termThemes(): TermTheme[] {
	return state.loaded?.list ?? [];
}

/** A theme by id; undefined for none, a custom one or before loading. */
export function findTermTheme(id: string | null | undefined): TermTheme | undefined {
	if (!id || !state.loaded) return undefined;
	return state.loaded.list.find((t) => t.id === id);
}

/** The app theme in use, for this choice and the system's appearance. */
function appTheme(choice: AppThemeChoice): Theme | undefined {
	const l = state.loaded;
	if (!l) return undefined;
	return l.resolve(
		{ theme: choice.theme, themeId: choice.themeId || undefined, themeLight: choice.themeLight || undefined, themeDark: choice.themeDark || undefined },
		state.dark,
		l.builtIn,
		{ light: l.light, dark: l.dark }
	);
}

function appPalette(choice: AppThemeChoice): TerminalPalette | undefined {
	return appTheme(choice)?.terminal;
}

/** The name of the app theme whose terminal colours are the default. */
export function appThemeName(choice: AppThemeChoice): string {
	return appTheme(choice)?.name ?? '';
}

/**
 * The colours a terminal paints with: `sessionTheme`, else `defaultTheme`,
 * else the app theme's. Reactive (themes loading, the OS turning dark).
 * Null until the themes have loaded.
 */
export function terminalPalette(sessionTheme: string | null | undefined, defaultTheme: string, choice: AppThemeChoice): ITheme | null {
	const p = findTermTheme(sessionTheme)?.palette ?? findTermTheme(defaultTheme)?.palette ?? appPalette(choice);
	return p ? { ...p } : null;
}
