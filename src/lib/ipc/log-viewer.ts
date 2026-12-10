import { invoke } from '@tauri-apps/api/core';

/** A session log as the viewer gets it. */
export interface OpenedLog {
	name: string;
	path: string;
	/** The file's bytes, base64. */
	data: string;
}

/**
 * The log `stream` is writing now, or (without a stream) a file picked in
 * the Open dialog starting in `folder`. Null when the dialog was cancelled.
 */
export function sessionLogOpen(opts: { stream?: string; folder?: string }): Promise<OpenedLog | null> {
	return invoke<OpenedLog | null>('session_log_open', { stream: opts.stream ?? null, folder: opts.folder ?? null });
}

/** Saves `text` where the person picks; false when cancelled. */
export function sessionLogExport(name: string, text: string): Promise<boolean> {
	return invoke<boolean>('session_log_export', { name, text });
}
