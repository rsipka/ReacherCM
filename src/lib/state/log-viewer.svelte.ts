/**
 * The session log viewer: which log it shows, if it is open. The file is
 * read by the backend (#lib/ipc/log-viewer), never by a path from here.
 */
import { sessionLogOpen } from '#lib/ipc/log-viewer.js';
import { getSettings } from '#lib/state/settings.svelte.js';
import { addToast } from '#lib/state/toasts.svelte.js';
import { fromBase64 } from '#lib/terminal/log-replay.js';

export interface ViewedLog {
	name: string;
	path: string;
	bytes: Uint8Array;
	/** The tab stream it was read from, so Reload reads it again. */
	stream?: string;
}

let current = $state.raw<ViewedLog | null>(null);

export function viewedLog(): ViewedLog | null {
	return current;
}

/** Shows a log that is already in memory. */
export function showLog(log: ViewedLog): void {
	current = log;
}

export function closeLogViewer(): void {
	current = null;
}

/** Opens the log a tab is writing now (the bottom bar's log menu). */
export async function viewTabLog(stream: string): Promise<void> {
	await load({ stream });
}

/** Asks for a log file and opens it. */
export async function pickLogToView(): Promise<void> {
	await load({ folder: getSettings().sessionLogFolder || undefined });
}

/** Reads the shown tab log again, for what was written since. */
export async function reloadViewedLog(): Promise<void> {
	if (current?.stream) await load({ stream: current.stream });
}

async function load(opts: { stream?: string; folder?: string }): Promise<void> {
	try {
		const log = await sessionLogOpen(opts);
		if (!log) return;
		current = { name: log.name, path: log.path, bytes: fromBase64(log.data), stream: opts.stream };
	} catch (e) {
		addToast(String(e), 'error');
	}
}
