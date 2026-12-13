/**
 * Whether a terminal shows its line-number/time column (#lib/terminal/gutter).
 * Settings turn the column on; a phone or tablet keeps it hidden unless
 * "Show on phones" is on, as it takes much of a narrow screen. Each terminal
 * can show or hide it for itself from its menu or bar, until it closes.
 */
import { SvelteMap } from 'svelte/reactivity';
import type { Settings } from './settings-store.js';

const shownIn = new SvelteMap<string, boolean>();

type GutterSettings = Pick<Settings, 'terminalLineNumbers' | 'terminalTimestamps' | 'terminalGutterPhones'>;

/** Line numbers or times are turned on in Settings. */
export function gutterEnabled(settings: GutterSettings): boolean {
	return settings.terminalLineNumbers || settings.terminalTimestamps;
}

/** Shown on this device unless the tab chose otherwise. */
export function gutterShown(tabId: string, settings: GutterSettings, mobile: boolean): boolean {
	if (!gutterEnabled(settings)) return false;
	return shownIn.get(tabId) ?? (!mobile || settings.terminalGutterPhones);
}

export function toggleGutter(tabId: string, settings: GutterSettings, mobile: boolean): void {
	const next = !gutterShown(tabId, settings, mobile);
	// Back to following the settings when they would give the same.
	if (next === (!mobile || settings.terminalGutterPhones)) shownIn.delete(tabId);
	else shownIn.set(tabId, next);
}

export function forgetGutter(tabId: string): void {
	shownIn.delete(tabId);
}
