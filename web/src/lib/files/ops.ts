/**
 * What the file manager's F5 Copy, F6 Move and F8 Delete do, on any two
 * folder trees (lib/files/fs.ts). No Svelte here, so
 * `npm run web-files:test` runs it in Node against folders in memory.
 */
import { parseTarget } from '#lib/explorer/copy-target.js';
import { baseName, copyTree, join, MAX_TRANSFER, normalize, type Fs, type FsEntry, type Progress } from './fs.ts';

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

export class Cancelled extends Error {
	constructor() {
		super('cancelled');
	}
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
}

/** A sum of the file sizes under `path` and its largest file. */
async function measure(fs: Fs, path: string, entry: FsEntry): Promise<{ largest: FsEntry & { path: string } | null }> {
	if (!entry.dir) return { largest: { ...entry, path } };
	let largest: (FsEntry & { path: string }) | null = null;
	for (const child of await fs.list(path)) {
		const found = (await measure(fs, join(path, child.name), child)).largest;
		if (found && (!largest || found.size > largest.size)) largest = found;
	}
	return { largest };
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

export class FolderInTheWay extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: a folder of that name is there`);
		this.path = path;
	}
}

/**
 * Copy or move `items` from one folder to another, on the same tree or
 * across two. A move within one tree renames; across trees it copies and
 * then deletes what was copied. Folders that exist on the target are
 * merged into; files there are overwritten only after `confirmOverwrite`.
 */
export async function transfer(job: TransferJob): Promise<TransferResult> {
	const same = job.from === job.to;
	const toDir = normalize(job.toDir);
	const target = (item: FsEntry) => join(toDir, job.items.length === 1 && job.name ? job.name : item.name);

	if (!(await job.to.isDir(toDir).catch(() => false))) throw new NoFolder(toDir);

	// What is in the way, and whether anything cannot work at all.
	const clashes: string[] = [];
	for (const item of job.items) {
		const src = join(job.fromDir, item.name);
		const dst = target(item);
		if (same && normalize(src) === normalize(dst)) throw new SameItem(src);
		if (same && item.dir && within(dst, src)) throw new IntoItself(src);
		const there = await job.to.stat(dst);
		if (!there) continue;
		if (there.dir && !item.dir) throw new FolderInTheWay(dst);
		if (!there.dir && item.dir) throw new FolderInTheWay(dst);
		if (same && job.move && there.dir) throw new FolderInTheWay(dst);
		clashes.push(baseName(dst));
	}
	// Whole files pass through the page: refuse one too big before starting.
	if (!(same && job.move)) {
		for (const item of job.items) {
			const { largest } = await measure(job.from, join(job.fromDir, item.name), item);
			if (largest && largest.size > MAX_TRANSFER) throw new TooBig(largest.name);
		}
	}
	if (clashes.length && !(await job.confirmOverwrite(clashes))) return { done: [], declined: true };

	const done: string[] = [];
	for (const item of job.items) {
		if (job.cancelled?.()) throw new Cancelled();
		const src = join(job.fromDir, item.name);
		const dst = target(item);
		if (same && job.move) {
			await job.from.rename(src, dst, clashes.includes(baseName(dst)));
		} else {
			const progress: Progress = (n, total) => job.progress?.(src, n, total);
			await copyCancellable(job, src, dst, progress);
			if (job.move) await removeTree(job.from, src, item.dir);
		}
		done.push(item.name);
	}
	return { done };
}

/** copyTree, checking for Cancel between files. */
async function copyCancellable(job: TransferJob, src: string, dst: string, progress: Progress): Promise<void> {
	if (job.cancelled?.()) throw new Cancelled();
	if (await job.from.isDir(src)) {
		if (!(await job.to.stat(dst))) await job.to.mkdir(dst);
		for (const entry of await job.from.list(src)) await copyCancellable(job, join(src, entry.name), join(dst, entry.name), progress);
		return;
	}
	await copyTree(job.from, src, job.to, dst, progress);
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
