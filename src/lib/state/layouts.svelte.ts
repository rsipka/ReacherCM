/**
 * Saved split layouts (see #lib/terminal/layouts): kept on this device, in
 * local storage, as recent sessions are. Only session ids and the split's
 * shape are stored; nothing of it syncs.
 *
 * Opening one connects its saved sessions the way a click in the session
 * list does (password prompts and all) and opens its local shells, then puts
 * each new tab in its pane as it appears. A session that does not open (it
 * was deleted, or its connect was cancelled) leaves its pane out.
 *
 * A workspace (#lib/terminal/workspaces) keeps every window: opening one puts
 * the main window back on its screen with its tabs, then opens each floating
 * window the same way, one after another, on its screen.
 */

import { untrack } from 'svelte';
import { getTabs, getSplit, createTab, setLayout, unsplit, activateTab } from '#lib/state/tabs.svelte.js';
import { requestSessionAction } from '#lib/state/palette.svelte.js';
import { isMobile } from '#lib/platform.js';
import { toSaved, savedLeaves, fill, claim, type SavedLayout, type SavedLeaf, type SavedNode } from '#lib/terminal/layouts.js';
import { windowLeaves, type KeptWindow, type WindowRect } from '#lib/terminal/float-windows.js';
import { parseSavedLayouts, makeWorkspace, placeWindows, type Workspace } from '#lib/terminal/workspaces.js';
import { reopenAround, canFloat, mainWindowNow, floatWindowsNow, placeMain, monitorList } from '#lib/state/windows.svelte.js';

const KEY = 'reach-split-layouts';
/** How long an opening layout waits for its sessions' tabs. */
const WAIT_MS = 120_000;
/** Once every session was asked to connect: how long a tab still has to appear. */
const GRACE_MS = 4000;

function load(): SavedLayout[] {
	try {
		return parseSavedLayouts(JSON.parse(localStorage.getItem(KEY) ?? '[]'));
	} catch {
		return [];
	}
}

let layouts = $state<SavedLayout[]>(typeof localStorage === 'undefined' ? [] : load());

function store(): void {
	try {
		localStorage.setItem(KEY, JSON.stringify(layouts));
	} catch {
		// Storage full or unavailable: the list just is not remembered.
	}
}

/** Read the saved list again (a floating window: saved in the main one since). */
export function reloadLayouts(): void {
	layouts = load();
}

export function getLayouts(): SavedLayout[] {
	return layouts;
}

/** The saved layout of this name (any case), for "Open at start". */
export function layoutNamed(name: string): SavedLayout | undefined {
	const n = name.trim().toLowerCase();
	return n ? layouts.find((l) => l.name.toLowerCase() === n) : undefined;
}

/** Can the split on screen be saved (two panes or more that can open again)? */
export function canSaveLayout(): boolean {
	return toSaved(getSplit(), getTabs()) !== null;
}

/** Can windows be saved here (a desktop, where there are floating windows)? */
export function canSaveWorkspace(): boolean {
	return canFloat();
}

function put(name: string, entry: Omit<SavedLayout, 'id' | 'name'>): void {
	const same = layoutNamed(name);
	const full: SavedLayout = { id: same?.id ?? crypto.randomUUID(), name, ...entry };
	layouts = same ? layouts.map((l) => (l.id === same.id ? full : l)) : [...layouts, full];
	store();
}

/** Save the split on screen under `name`; a layout of that name is replaced. */
export function saveLayout(name: string): boolean {
	const tree = toSaved(getSplit(), getTabs());
	const n = name.trim();
	if (!tree || !n) return false;
	put(n, { tree });
	return true;
}

/**
 * Save every window as it stands under `name`: the main window and each
 * floating one, with its screen, place, tabs and split. False when no window
 * shows a tab that can open again.
 */
export async function saveWorkspace(name: string): Promise<boolean> {
	const n = name.trim();
	if (!n) return false;
	const [main, windows] = await Promise.all([mainWindowNow(), floatWindowsNow()]);
	const workspace = makeWorkspace(main, windows);
	if (!workspace) return false;
	put(n, { tree: null, workspace });
	return true;
}

export function deleteLayout(id: string): void {
	layouts = layouts.filter((l) => l.id !== id);
	store();
}

let stopWaiting: (() => void) | null = null;

/**
 * Open the tabs `leaves` here: local shells at once, saved sessions through
 * the session list. `onChange` is told each time a tab takes its slot.
 * Resolves with the tab in each slot (null: it did not open) once all are
 * there, or once every session was asked and a little time has passed, or
 * when another layout starts opening.
 */
function gather(leaves: SavedLeaf[], onChange: (slots: (string | null)[]) => void): Promise<(string | null)[]> {
	stopWaiting?.();
	const slots: (string | null)[] = leaves.map(() => null);
	const before = new Set(getTabs().map((t) => t.id));
	// Local shells open at once; not on a phone or tablet, which has none.
	leaves.forEach((leaf, i) => {
		if ('local' in leaf && !isMobile()) {
			const tab = createTab('local', undefined, undefined, undefined, undefined, leaf.command, leaf.wslDistro);
			before.add(tab.id);
			slots[i] = tab.id;
		}
	});
	onChange(slots);
	const sessions = leaves.flatMap((l) => ('session' in l ? [l.session] : []));

	return new Promise((resolve) => {
		let done = false;
		let grace: ReturnType<typeof setTimeout> | undefined;
		const finish = () => {
			if (done) return;
			done = true;
			clearTimeout(timer);
			clearTimeout(grace);
			stop();
			if (stopWaiting === finish) stopWaiting = null;
			resolve(slots);
		};
		// New tabs from the saved sessions take their slots as they appear.
		const stop = $effect.root(() => {
			$effect(() => {
				let changed = false;
				for (const tab of getTabs()) {
					const sid = tab.sessionId;
					if (before.has(tab.id) || !sid) continue;
					before.add(tab.id);
					const i = claim(leaves, slots, sid);
					if (i < 0) continue;
					slots[i] = tab.id;
					changed = true;
				}
				if (changed) untrack(() => onChange(slots));
				if (slots.every((x) => x !== null)) queueMicrotask(finish);
			});
		});
		const timer = setTimeout(finish, WAIT_MS);
		stopWaiting = finish;
		if (sessions.length === 0) {
			queueMicrotask(finish);
			return;
		}
		requestSessionAction({
			kind: 'connect-many',
			sessionIds: sessions,
			// A prompt cancelled, a session gone: its slot stays empty.
			done: () => {
				clearTimeout(grace);
				grace = setTimeout(finish, GRACE_MS);
			}
		});
	});
}

/** Show `tree` here, its panes filled as their tabs come; other tabs open beside it. */
function openHere(tree: SavedNode | null, extra: SavedLeaf[]): Promise<(string | null)[]> {
	const inTree = tree ? savedLeaves(tree) : [];
	const keep = getSplit();
	if (tree) unsplit();
	return gather([...inTree, ...extra], (slots) => {
		if (tree) {
			setLayout(fill(tree, slots.slice(0, inTree.length)));
			const last = getTabs().find((t) => t.active);
			if (last) activateTab(last.id);
		} else {
			// New tabs must not take the panes of the split on screen.
			setLayout(keep);
		}
	});
}

/** Open a saved layout: its sessions connect and fill their panes as they come. A workspace opens all its windows. */
export function openLayout(id: string): void {
	const saved = layouts.find((l) => l.id === id);
	if (!saved) return;
	if (saved.workspace) void openWorkspace(saved.workspace);
	else if (saved.tree) void openHere(saved.tree, []);
}

let opening = false;

/**
 * Open a workspace: the main window to its screen with its tabs, then each
 * floating window, one after another, on its screen (or stacked on the main
 * one when its screen is gone; see placeWindows).
 */
export async function openWorkspace(ws: Workspace): Promise<void> {
	if (opening) return;
	opening = true;
	try {
		const rects = canFloat() ? placeWindows([ws.main.placement, ...ws.windows.map((w) => w.placement)], await monitorList()) : [];
		const mainRect = rects[0];
		if (mainRect) await placeMain(mainRect);
		const { leaves } = windowLeaves(ws.main);
		const inTree = ws.main.tree ? savedLeaves(ws.main.tree).length : 0;
		if (leaves.length) await openHere(ws.main.tree, leaves.slice(inTree));
		// A phone has one window: everything opens in it.
		for (let i = 0; i < ws.windows.length; i++) {
			if (canFloat()) await openKept(ws.windows[i], rects[i + 1] ?? null);
			else await openHere(null, windowLeaves(ws.windows[i]).leaves);
		}
	} finally {
		opening = false;
	}
}

/**
 * A floating window kept from the last run (#lib/state/windows), or one of a
 * workspace, opened again: its sessions connect here, as a layout's do, then
 * move to a window of their own, at `rect` or where it was. Resolves once that
 * window is asked for.
 */
export async function openKept(kept: KeptWindow, rect: WindowRect | null = null): Promise<void> {
	const { leaves, inTree } = windowLeaves(kept);
	const keep = getSplit();
	const slots = await gather(leaves, () => setLayout(keep));
	setLayout(keep);
	const ids = slots.filter((x): x is string => x !== null);
	const layout = kept.tree ? fill(kept.tree, slots.slice(0, inTree)) : null;
	await reopenAround(ids, kept, layout, rect);
}
