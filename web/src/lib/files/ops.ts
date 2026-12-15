/**
 * What the file manager's F5 Copy, F6 Move and F8 Delete do, on any two
 * folder trees (lib/files/fs.ts). No Svelte here, so
 * `npm run web-files:test` runs it in Node against folders in memory.
 */
import { parseTarget } from '#lib/explorer/copy-target.js';
import { Cancelled, Conflict, copyTree, FolderInTheWay, join, MAX_TRANSFER, normalize, type Fs, type FsEntry } from './fs.ts';

export { Cancelled, Conflict, FolderInTheWay };

/** Where an F5/F6 target goes: a folder and a name in it, per item. */
export interface Destination {
	/** true: into the source's own tree (a name alone, as F6 renames). */
	here: boolean;
	dir: string;
	/** A new name, for a single item. */
	name?: string;
}

/**
 * Read the dialog's text as Total Commander does: a name alone stays in
 * the source folder; a path is on the other pane, relative to its folder.
 */
export function destination(text: string, sourceDir: string, otherDir: string): Destination | undefined {
	const target = parseTarget('remote', otherDir, text);
	if (!target) return undefined;
	if (target.kind === 'here') return { here: true, dir: sourceDir, name: target.name };
	return { here: false, dir: normalize(target.dir), name: target.name };
}

export class TooBig extends Error {
	readonly file: string;
	constructor(file: string) {
		super(`${file} is too big`);
		this.file = file;
	}
}

export interface TransferJob {
	from: Fs;
	fromDir: string;
	items: FsEntry[];
	to: Fs;
	toDir: string;
	/** A new name, for a single item. */
	name?: string;
	move: boolean;
	/** Asked once, with the names that would be overwritten; false stops. */
	confirmOverwrite: (names: string[]) => Promise<boolean> | boolean;
	/** Per file: its path and the bytes so far. */
	progress?: (path: string, done: number, total: number | null) => void;
	/** Checked between files. */
	cancelled?: () => boolean;
}

/** One copy or move; `done` lists the source names that went. */
export interface TransferResult {
	done: string[];
	/** Nothing happened: the person said no to overwriting. */
	declined?: boolean;
	/** A move between two different places was done as a copy: the
	 *  originals are all still there (see `transfer`). */
	copiedOnly?: boolean;
}

/** The largest file under `path`. */
async function largest(fs: Fs, path: string, entry: FsEntry): Promise<FsEntry | null> {
	if (!entry.dir || entry.link) return entry.dir ? null : entry;
	let best: FsEntry | null = null;
	for (const child of await fs.list(path)) {
		const found = await largest(fs, join(path, child.name), child);
		if (found && (!best || found.size > best.size)) best = found;
	}
	return best;
}

/** Whether `inner` is `outer` or inside it. */
function within(inner: string, outer: string): boolean {
	const a = normalize(inner);
	const b = normalize(outer);
	return a === b || a.startsWith(b === '/' ? '/' : `${b}/`);
}

export class SameItem extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: copy onto itself`);
		this.path = path;
	}
}

export class IntoItself extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: a folder cannot go inside itself`);
		this.path = path;
	}
}

export class NoFolder extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: no such folder`);
		this.path = path;
	}
}

/**
 * Two connections can reach the same server (two tabs of one session, or
 * two sessions for one machine): what one writes, the other sees. A
 * hidden marker written into `dir` through `to` tells whether `from` sees
 * the same folder at `dir` (one tree: a move is a rename), and whether it
 * sees it at `fromDir` (the same folder under another path).
 */
async function probe(from: Fs, fromDir: string, to: Fs, dir: string): Promise<{ sameTree: boolean; sameDir: boolean }> {
	if (from === to) return { sameTree: true, sameDir: normalize(fromDir) === normalize(dir) };
	if (from.kind !== to.kind) return { sameTree: false, sameDir: false };
	const marker = `.reachercm-probe-${Math.random().toString(36).slice(2, 12)}`;
	const at = join(dir, marker);
	await to.create(at, new Uint8Array());
	try {
		const sameTree = !!(await from.stat(at));
		const sameDir = sameTree ? normalize(fromDir) === normalize(dir) : !!(await from.stat(join(fromDir, marker)));
		return { sameTree, sameDir };
	} finally {
		await to.remove(at, false).catch(() => undefined);
	}
}

/**
 * Target files a copy of `src` to `dst` would replace (merging into
 * folders that exist), as normalized paths; a file where a folder is, or
 * the other way round, refuses the whole copy.
 */
async function clashes(from: Fs, src: string, to: Fs, dst: string, out: string[]): Promise<void> {
	const there = await to.stat(dst);
	if (!there) return;
	const self = await from.stat(src);
	const dir = !!self && (self.dir || (self.link && (await from.isDir(src))));
	if (there.dir !== dir) throw new FolderInTheWay(dst);
	if (!dir) {
		out.push(normalize(dst));
		return;
	}
	for (const entry of await from.list(src)) await clashes(from, join(src, entry.name), to, join(dst, entry.name), out);
}

/**
 * Copy or move `items` from one folder to another, on the same tree or
 * across two. A move within one tree (also through two connections to
 * one server as the same account) renames; otherwise it only copies
 * (`copiedOnly`). Folders that exist on the target are merged
 * into; every file that would be replaced, also deep inside them, is
 * named in `confirmOverwrite` first, and a file that appears at a target
 * after that stops the copy rather than being overwritten.
 */
export async function transfer(job: TransferJob): Promise<TransferResult> {
	const toDir = normalize(job.toDir);
	const target = (item: FsEntry) => join(toDir, job.items.length === 1 && job.name ? job.name : item.name);

	if (!(await job.to.isDir(toDir).catch(() => false))) throw new NoFolder(toDir);
	const { sameTree, sameDir } = await probe(job.from, job.fromDir, job.to, toDir);
	// A move within one tree is a rename, done through the source's
	// connection, but only when both sides act as the same account (else it
	// could fail, or leave files owned by the wrong user). Everything else,
	// copies always, writes through the destination the person chose.
	const sameAccount = job.from === job.to || (!!job.from.account && job.from.account === job.to.account);
	const rename = sameTree && job.move && sameAccount;
	const to = rename ? job.from : job.to;

	const replace: string[] = [];
	for (const item of job.items) {
		const src = join(job.fromDir, item.name);
		const dst = target(item);
		if ((sameTree && normalize(src) === normalize(dst)) || (sameDir && baseNameOf(dst) === item.name)) throw new SameItem(src);
		if (sameTree && item.dir && within(dst, src)) throw new IntoItself(src);
		if (rename) {
			const there = await to.stat(dst);
			if (!there) continue;
			if (there.dir || item.dir) throw new FolderInTheWay(dst);
			replace.push(normalize(dst));
		} else {
			await clashes(job.from, src, to, dst, replace);
		}
	}
	// Whole files pass through the page: refuse one too big before starting.
	if (!rename) {
		for (const item of job.items) {
			const big = await largest(job.from, join(job.fromDir, item.name), item);
			if (big && big.size > MAX_TRANSFER) throw new TooBig(big.name);
		}
	}
	if (replace.length) {
		const shown = replace.map((p) => (p.startsWith(`${toDir}/`) ? p.slice(toDir.length + 1) : p));
		if (!(await job.confirmOverwrite(shown))) return { done: [], declined: true };
	}

	const done: string[] = [];
	const allowed = new Set(replace);
	for (const item of job.items) {
		if (job.cancelled?.()) throw new Cancelled();
		const src = join(job.fromDir, item.name);
		const dst = target(item);
		if (rename) {
			const there = await to.stat(dst);
			if (there && !allowed.has(normalize(dst))) throw new Conflict(dst);
			await to.rename(src, dst, !!there);
		} else {
			await copyTree(job.from, src, to, dst, { replace: allowed, progress: job.progress, cancelled: job.cancelled });
		}
		done.push(item.name);
	}
	// Between two different places a move only copies. Deleting the
	// originals afterwards can't be made safe from the browser (another
	// program may still be writing to one after it was checked), so that
	// is left to the person (F8), with the originals marked.
	return job.move && !rename ? { done, copiedOnly: true } : { done };
}

function baseNameOf(path: string): string {
	return path.slice(path.lastIndexOf('/') + 1);
}

/** Delete a file, or a folder with all it holds. A link to a folder goes
 *  as a link (its target is left alone). */
export async function removeTree(fs: Fs, path: string, dir: boolean, cancelled?: () => boolean): Promise<void> {
	if (cancelled?.()) throw new Cancelled();
	if (dir) {
		for (const entry of await fs.list(path)) await removeTree(fs, join(path, entry.name), entry.dir && !entry.link, cancelled);
	}
	await fs.remove(path, dir);
}
