// The servers a file manager pane can show: every open tab that is logged
// in over SSH offers its own SFTP, so a pane can show another tab's server
// beside this one (copy between two servers). Nothing is saved: a source
// lasts while its tab is open and connected.

import type { WebSftp } from '../ssh';

export interface FileSource {
	/** The tab's id. */
	id: string;
	/** The session's name, as the pane's picker shows it. */
	label: string;
	/** Who the tab is logged in as: `user@host:port`. */
	account: string;
	/** The tab's SFTP, opened on first use and kept by the tab. */
	open(): Promise<WebSftp>;
}

const state = $state<{ list: FileSource[] }>({ list: [] });

/** Tab `id` offers its server's files (or no longer does, with null). */
export function registerSource(id: string, source: FileSource | null): void {
	state.list = state.list.filter((s) => s.id !== id);
	if (source) state.list.push(source);
}

/** The servers open in tabs now. */
export function fileSources(): FileSource[] {
	return state.list;
}
