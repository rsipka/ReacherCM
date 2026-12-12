/**
 * Multi-monitor workspaces: a saved layout that keeps every window, not only
 * the split in the main one. Each window is kept as a floating window is at
 * quit (#lib/terminal/float-windows: its screen, its place on it, its tabs and
 * split), the main window too. The rules, kept apart from the state
 * (#lib/state/layouts) so they can be tested as they run.
 *
 * Opening one where the screens differ (a laptop away from its desk): a
 * window whose screen is there goes back on it; one whose screen is gone goes
 * to the main screen, scaled by position, and those are stacked a little down
 * and right of each other so none hides another.
 */

import { parseLayouts, type SavedLayout, type SavedLeaf } from '#lib/terminal/layouts.js';
import { parseKept, parsePlacement, restoreRect, windowLeaves, MIN_WIDTH, MIN_HEIGHT, type KeptWindow, type MonitorInfo, type Placement, type WindowRect } from '#lib/terminal/float-windows.js';

/** Every window of a workspace: the main one first, then the floating ones. */
export interface Workspace {
	/** The main window: where it was, and its tabs and split (it may have none). */
	main: KeptWindow;
	/** The floating windows, in the order they open. */
	windows: KeptWindow[];
}

/** How far each window put on the main screen in place of a missing one moves down and right. */
export const STACK_STEP = 32;

/** The tabs of every window, main first, each once per window. */
export function workspaceLeaves(ws: Workspace): SavedLeaf[] {
	return [ws.main, ...ws.windows].flatMap((w) => windowTabs(w));
}

/** A kept window's tabs: its split's panes in order, then its other tabs. */
export function windowTabs(w: KeptWindow): SavedLeaf[] {
	return windowLeaves(w).leaves;
}

/** A workspace as it is saved, or null when no window has a tab that can open again. */
export function makeWorkspace(main: KeptWindow, windows: KeptWindow[]): Workspace | null {
	const ws = { main, windows: windows.filter((w) => windowTabs(w).length > 0) };
	return workspaceLeaves(ws).length > 0 ? ws : null;
}

/** Is the screen a place was kept on connected now (by name, else by size when it had no name)? */
export function screenThere(p: Placement, monitors: MonitorInfo[]): boolean {
	const want = p.monitor;
	if (!want) return false;
	if (want.name) return monitors.some((m) => m.name === want.name);
	return monitors.some((m) => m.size.width === want.width && m.size.height === want.height);
}

/**
 * Where each window opens: on its screen when that is connected, else on the
 * main one, stacked. A window put on the main screen in place of a missing
 * one does not go full screen there (it would cover the main window).
 * A null place stays null: the window opens where the system puts it.
 */
export function placeWindows(places: (Placement | null)[], monitors: MonitorInfo[]): (WindowRect | null)[] {
	let moved = 0;
	return places.map((p) => {
		if (!p) return null;
		const r = restoreRect(p, monitors);
		if (monitors.length === 0 || screenThere(p, monitors)) return r;
		const m = monitors[0];
		const step = STACK_STEP * Math.min(moved++, 8);
		// A window as big as the screen gets smaller, so the step still shows.
		const width = Math.max(MIN_WIDTH, Math.min(r.width, m.size.width - step));
		const height = Math.max(MIN_HEIGHT, Math.min(r.height, m.size.height - step));
		const x = Math.min(m.position.x + m.size.width - width, r.x + step);
		const y = Math.min(m.position.y + m.size.height - height, r.y + step);
		return { x: Math.max(m.position.x, x), y: Math.max(m.position.y, y), width, height, maximized: r.maximized };
	});
}

/** What the layouts list says of a workspace: its windows, its screens and how many of those are missing now. */
export function describeWorkspace(ws: Workspace, monitors: MonitorInfo[] | null): { windows: number; screens: number; missing: number } {
	const places = [ws.main, ...ws.windows].map((w) => w.placement).filter((p): p is Placement => !!p);
	const keyOf = (p: Placement) => (p.monitor ? `${p.monitor.name ?? ''}:${p.monitor.name ? '' : `${p.monitor.width}x${p.monitor.height}`}` : '');
	const screens = new Map<string, Placement>();
	for (const p of places) if (p.monitor) screens.set(keyOf(p), p);
	const missing = monitors && monitors.length > 0 ? [...screens.values()].filter((p) => !screenThere(p, monitors)).length : 0;
	return { windows: 1 + ws.windows.length, screens: Math.max(1, screens.size), missing };
}

function parseMain(raw: unknown): KeptWindow | null {
	if (!raw || typeof raw !== 'object') return null;
	const [kept] = parseKept([raw]);
	if (kept) return kept;
	// The main window may keep no tab, only its place.
	return { placement: parsePlacement((raw as Record<string, unknown>).placement), tabs: [], tree: null };
}

export function parseWorkspace(raw: unknown): Workspace | null {
	if (!raw || typeof raw !== 'object') return null;
	const o = raw as Record<string, unknown>;
	const main = parseMain(o.main);
	if (!main) return null;
	return makeWorkspace(main, parseKept(Array.isArray(o.windows) ? o.windows : []));
}

/** Saved layouts read back, workspaces among them: anything not shaped like one is dropped. */
export function parseSavedLayouts(raw: unknown): SavedLayout[] {
	if (!Array.isArray(raw)) return [];
	const out: SavedLayout[] = [];
	for (const x of raw) {
		if (!x || typeof x !== 'object') continue;
		const o = x as Record<string, unknown>;
		if (o.workspace !== undefined) {
			const ws = parseWorkspace(o.workspace);
			if (ws && typeof o.id === 'string' && typeof o.name === 'string') out.push({ id: o.id, name: o.name, tree: null, workspace: ws });
			continue;
		}
		out.push(...parseLayouts([x]));
	}
	return out;
}
