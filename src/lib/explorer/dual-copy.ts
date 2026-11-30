/**
 * Copying between the two sides of the full-pane file manager. Uploads take
 * a whole folder in one transfer (the backend walks it); a server folder is
 * walked here and fetched file by file, since a download is one file.
 */
import { sftpDownload, sftpListDir, sftpUpload } from '#lib/ipc/sftp.js';
import { localPrepareDownloadDir } from '#lib/ipc/localfs.js';
import { runTransfer } from './run-transfer.js';
import { remoteJoin, type PaneKind } from './pane.svelte.js';
import type { FileEntry } from '#lib/state/explorer.svelte.js';

/** How one item's copy ended. */
export type CopyOutcome = 'done' | 'cancelled' | { error: string };

function errorText(err: unknown): string {
	return err instanceof Error ? err.message : String(err);
}

/** Fetch a server folder beneath the original local pane directory.
 *  False when the person cancelled a file. */
async function downloadTree(conn: string, remoteDir: string, root: string, parents: string[], onId?: (id: string) => void): Promise<boolean> {
	await localPrepareDownloadDir(root, parents);
	const children = await sftpListDir(conn, remoteDir);
	for (const child of children) {
		const names = [...parents, child.name];
		if (child.isDirectory) {
			if (!(await downloadTree(conn, child.path, root, names, onId))) return false;
			continue;
		}
		const done = await runTransfer({
			kind: 'downloading',
			connectionId: conn,
			filename: child.name,
			totalBytes: child.size,
			start: (id) => sftpDownload(conn, child.path, { root, names }, id),
			onId
		});
		if (!done) return false;
	}
	return true;
}

/** Copy one entry of the `from` side into `toDir` on the other side, as
 *  `name` (its own name unless given). `onId` hears the id of each transfer
 *  as it starts. */
export async function copyEntry(conn: string, entry: FileEntry, from: PaneKind, toDir: string, onId?: (id: string) => void, name: string = entry.name): Promise<CopyOutcome> {
	try {
		if (from === 'local') {
			const done = await runTransfer({
				kind: 'uploading',
				connectionId: conn,
				filename: entry.name,
				totalBytes: entry.isDirectory ? 0 : entry.size,
				start: (id) => sftpUpload(conn, entry.path, remoteJoin(toDir, name), id),
				onId
			});
			return done ? 'done' : 'cancelled';
		}
		if (entry.isDirectory) {
			return (await downloadTree(conn, entry.path, toDir, [name], onId)) ? 'done' : 'cancelled';
		}
		const done = await runTransfer({
			kind: 'downloading',
			connectionId: conn,
			filename: entry.name,
			totalBytes: entry.size,
			start: (id) => sftpDownload(conn, entry.path, { root: toDir, names: [name] }, id),
			onId
		});
		return done ? 'done' : 'cancelled';
	} catch (err) {
		return { error: errorText(err) };
	}
}
