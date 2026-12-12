/**
 * Tab colours by saved session: what the tab bar, split panes and floating
 * windows tint a session's tabs with (see #lib/sessions/tab-colors).
 *
 * The session list hands over the sessions and folders it holds whenever
 * they change; a window without one (a floating window, or the list not
 * shown) reads them itself, and again after a sync, an edit elsewhere, or
 * when the window gets focus.
 */

import { listen } from '@tauri-apps/api/event';
import { sessionList, sessionListFolders, type Folder, type SessionConfig } from '#lib/ipc/sessions.js';
import { resolveTabColor, type TabColorFolder } from '#lib/sessions/tab-colors.js';
import { tagColorCss } from '#lib/sessions/tags.js';
import { getSettings } from './settings.svelte.js';
import { tagMarkers } from './tags.svelte.js';

let sessions = $state<readonly SessionConfig[]>([]);
let folders = $state<readonly Folder[]>([]);
/** Session lists on screen handing their data over. */
let publishers = 0;
let started = false;

async function load(): Promise<void> {
	if (publishers > 0) return;
	try {
		const [s, f] = await Promise.all([sessionList(), sessionListFolders()]);
		if (publishers > 0) return;
		sessions = s;
		folders = f;
	} catch {
		// Locked vault: no colours until it opens.
	}
}

function ensure(): void {
	if (started || typeof window === 'undefined') return;
	started = true;
	void load();
	const reload = () => void load();
	window.addEventListener('reach:sessions-changed', reload);
	window.addEventListener('focus', reload);
	void listen('vault-synced', reload).catch(() => {});
}

/** The session list's data, every time it changes. */
export function publishSessionData(next: readonly SessionConfig[], nextFolders: readonly Folder[]): void {
	sessions = next;
	folders = nextFolders;
}

/** A session list starts handing its data over; the call returned is made
 *  when it goes away, and this window reads the data itself again. */
export function attachPublisher(): () => void {
	publishers++;
	return () => {
		publishers--;
		if (publishers === 0) void load();
	};
}

let colors = $derived.by(() => {
	const source = getSettings().tabColors ?? 'folder-icons';
	const out = new Map<string, string>();
	if (source === 'off') return out;
	const byId = new Map<string, TabColorFolder>(folders.map((f) => [f.id, f]));
	for (const s of sessions) {
		const tagColor = (tags: readonly string[]) => {
			for (const m of tagMarkers(tags, s.vault_id ?? null)) {
				const css = tagColorCss(m.color);
				if (css) return { css, tag: m.tag };
			}
			return null;
		};
		const c = resolveTabColor(s, byId, source, source === 'tags' ? tagColor : undefined);
		if (c) out.set(s.id, c.css);
	}
	return out;
});

/** The CSS colour of a saved session's tabs, or undefined for none. */
export function tabColorOf(sessionId: string | null | undefined): string | undefined {
	ensure();
	return sessionId ? colors.get(sessionId) : undefined;
}

/** The folders as last read, for pickers that show what a session inherits. */
export function tabColorFolders(): readonly Folder[] {
	ensure();
	return folders;
}
