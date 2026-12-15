/**
 * The file manager's two kinds of folder tree behind one interface: a
 * server over SFTP (the session's own, or another open tab's), and a
 * folder on this computer the person picked (the browser's File System
 * Access, Chromium-based browsers). Paths are always `/`-separated; a
 * picked folder's own root is `/`.
 */
import type { WebSftp } from '../ssh';

export interface FsEntry {
	name: string;
	dir: boolean;
	link: boolean;
	size: number;
	/** Seconds since 1970, when known. */
	mtime: number | null;
}

export type Progress = (done: number, total: number | null) => void;

export interface Fs {
	/** 'remote' for a server, 'local' for a folder on this computer. */
	readonly kind: 'remote' | 'local';
	/** Who it acts as (`user@host:port` for a server): two trees with the
	 *  same account may rename between them through one connection. */
	readonly account?: string;
	home(): Promise<string>;
	list(path: string): Promise<FsEntry[]>;
	/** What is at `path` (a link as itself), null when nothing is. */
	stat(path: string): Promise<Omit<FsEntry, 'name'> | null>;
	/** Whether `path` is a folder, following links. */
	isDir(path: string): Promise<boolean>;
	read(path: string, progress?: Progress): Promise<Uint8Array>;
	/** Write a whole file, replacing one that is there. */
	write(path: string, data: Uint8Array, progress?: Progress): Promise<void>;
	/** Write a new file; throws Conflict if something has the name. */
	create(path: string, data: Uint8Array, progress?: Progress): Promise<void>;
	mkdir(path: string): Promise<void>;
	/** A file, or an empty folder when `dir`. */
	remove(path: string, dir: boolean): Promise<void>;
	/** Rename within this tree; `replace` lets it take the place of a file. */
	rename(from: string, to: string, replace: boolean): Promise<void>;
}

/** Files pass through the page's memory whole: keep them to a size a tab can hold. */
export const MAX_TRANSFER = 512 * 1024 * 1024;

export function join(dir: string, name: string): string {
	return dir.endsWith('/') ? `${dir}${name}` : `${dir}/${name}`;
}

export function parent(dir: string): string {
	const cut = dir.replace(/\/+$/, '').lastIndexOf('/');
	return cut <= 0 ? '/' : dir.slice(0, cut);
}

export function baseName(path: string): string {
	const trimmed = path.replace(/\/+$/, '');
	return trimmed.slice(trimmed.lastIndexOf('/') + 1) || '/';
}

/** A path without `.`/`..` parts and repeated slashes; always absolute. */
export function normalize(path: string): string {
	const out: string[] = [];
	for (const part of path.split('/')) {
		if (!part || part === '.') continue;
		if (part === '..') out.pop();
		else out.push(part);
	}
	return '/' + out.join('/');
}

export function size(bytes: number): string {
	if (bytes < 1024) return `${bytes} B`;
	const units = ['KiB', 'MiB', 'GiB', 'TiB'];
	let value = bytes / 1024;
	let unit = 0;
	while (value >= 1024 && unit < units.length - 1) {
		value /= 1024;
		unit++;
	}
	return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

export function reason(e: unknown): string {
	return (e instanceof Error ? e.message : String(e)).replace(/^sftp: /, '');
}

/** Folders first, then by name as people sort (2 before 10). */
export function sortEntries(list: FsEntry[]): FsEntry[] {
	return list.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name, undefined, { numeric: true }));
}

/** A server over SFTP. */
export class SftpFs implements Fs {
	readonly kind = 'remote' as const;
	readonly account: string;
	private readonly sftp: WebSftp;
	constructor(sftp: WebSftp, account: string) {
		this.sftp = sftp;
		this.account = account;
	}

	async home() {
		return (await this.sftp.realpath('.')) as string;
	}
	async list(path: string) {
		const raw = (await this.sftp.list(path)) as (FsEntry & { permissions: number | null })[];
		return raw.map(({ name, dir, link, size, mtime }) => ({ name, dir, link, size, mtime }));
	}
	async stat(path: string) {
		return ((await this.sftp.stat(path)) as Omit<FsEntry, 'name'> | null) ?? null;
	}
	async isDir(path: string) {
		return (await this.sftp.isDir(path)) as boolean;
	}
	async read(path: string, progress?: Progress) {
		return (await this.sftp.download(path, progress)) as Uint8Array;
	}
	async write(path: string, data: Uint8Array, progress?: Progress) {
		await this.sftp.upload(path, data, progress);
	}
	async create(path: string, data: Uint8Array, progress?: Progress) {
		try {
			await this.sftp.create(path, data, progress);
		} catch (e) {
			if (reason(e) === 'exists') throw new Conflict(path);
			throw e;
		}
	}
	async mkdir(path: string) {
		await this.sftp.mkdir(path);
	}
	async remove(path: string, dir: boolean) {
		await this.sftp.remove(path, dir);
	}
	async rename(from: string, to: string, replace: boolean) {
		await (replace ? this.sftp.replace(from, to) : this.sftp.rename(from, to));
	}
}

// ---- A folder on this computer (File System Access) ------------------------

interface DirHandle {
	kind: 'directory';
	name: string;
	values(): AsyncIterable<DirHandle | FileHandle>;
	getDirectoryHandle(name: string, options?: { create?: boolean }): Promise<DirHandle>;
	getFileHandle(name: string, options?: { create?: boolean }): Promise<FileHandle>;
	removeEntry(name: string, options?: { recursive?: boolean }): Promise<void>;
	move?(parent: DirHandle, name: string): Promise<void>;
	queryPermission?(options: { mode: 'read' | 'readwrite' }): Promise<PermissionState>;
	requestPermission?(options: { mode: 'read' | 'readwrite' }): Promise<PermissionState>;
}
interface FileHandle {
	kind: 'file';
	name: string;
	getFile(): Promise<File>;
	createWritable(): Promise<{ write(data: BufferSource | Blob): Promise<void>; close(): Promise<void>; abort?(): Promise<void> }>;
	move?(parent: DirHandle, name: string): Promise<void>;
}

type PickerWindow = Window & { showDirectoryPicker?: (options?: { mode?: 'read' | 'readwrite'; id?: string }) => Promise<DirHandle> };

/** Whether this browser lets a page open a folder on this computer. */
export function canPickFolder(): boolean {
	return typeof window !== 'undefined' && typeof (window as PickerWindow).showDirectoryPicker === 'function';
}

/** Ask for a folder on this computer; null when the person cancelled. */
export async function pickFolder(): Promise<LocalFs | null> {
	try {
		const handle = await (window as PickerWindow).showDirectoryPicker!({ mode: 'readwrite', id: 'reachercm-files' });
		return new LocalFs(handle);
	} catch (e) {
		if (e instanceof DOMException && e.name === 'AbortError') return null;
		throw e;
	}
}

function parts(path: string): string[] {
	return normalize(path).split('/').filter(Boolean);
}

function missing(path: string): Error {
	return new Error(`${path}: no such file or folder`);
}

/** A folder on this computer; `/` is the picked folder itself. */
export class LocalFs implements Fs {
	readonly kind = 'local' as const;
	private readonly root: DirHandle;
	constructor(root: DirHandle) {
		this.root = root;
	}

	/** The picked folder's own name, for the pane's label. */
	get name(): string {
		return this.root.name;
	}

	async home() {
		return '/';
	}

	private async dir(path: string, create = false): Promise<DirHandle> {
		let at = this.root;
		for (const part of parts(path)) {
			try {
				at = await at.getDirectoryHandle(part, { create });
			} catch (e) {
				if (e instanceof DOMException && (e.name === 'NotFoundError' || e.name === 'TypeMismatchError')) throw missing(path);
				throw e;
			}
		}
		return at;
	}

	/** The folder holding `path`, and its own name. */
	private async split(path: string): Promise<[DirHandle, string]> {
		const all = parts(path);
		const name = all.pop();
		if (!name) throw new Error('/: the picked folder itself');
		return [await this.dir('/' + all.join('/')), name];
	}

	private async entry(path: string): Promise<DirHandle | FileHandle | null> {
		if (parts(path).length === 0) return this.root;
		let folder: DirHandle;
		let name: string;
		try {
			[folder, name] = await this.split(path);
		} catch {
			return null;
		}
		for (const get of [() => folder.getFileHandle(name), () => folder.getDirectoryHandle(name)] as (() => Promise<DirHandle | FileHandle>)[]) {
			try {
				return await get();
			} catch (e) {
				if (!(e instanceof DOMException) || (e.name !== 'TypeMismatchError' && e.name !== 'NotFoundError')) throw e;
			}
		}
		return null;
	}

	async list(path: string) {
		const out: FsEntry[] = [];
		for await (const handle of (await this.dir(path)).values()) {
			if (handle.kind === 'directory') {
				out.push({ name: handle.name, dir: true, link: false, size: 0, mtime: null });
			} else {
				const file = await handle.getFile();
				out.push({ name: handle.name, dir: false, link: false, size: file.size, mtime: Math.floor(file.lastModified / 1000) });
			}
		}
		return out;
	}

	async stat(path: string) {
		const handle = await this.entry(path);
		if (!handle) return null;
		if (handle.kind === 'directory') return { dir: true, link: false, size: 0, mtime: null };
		const file = await handle.getFile();
		return { dir: false, link: false, size: file.size, mtime: Math.floor(file.lastModified / 1000) };
	}

	async isDir(path: string) {
		return (await this.entry(path))?.kind === 'directory';
	}

	async read(path: string, progress?: Progress) {
		const handle = await this.entry(path);
		if (!handle || handle.kind !== 'file') throw missing(path);
		const file = await handle.getFile();
		const data = new Uint8Array(await file.arrayBuffer());
		progress?.(data.length, data.length);
		return data;
	}

	async write(path: string, data: Uint8Array, progress?: Progress) {
		const [folder, name] = await this.split(path);
		const handle = await folder.getFileHandle(name, { create: true });
		// The browser writes to a hidden copy and swaps it in on close, so a
		// failed write leaves the file as it was.
		const out = await handle.createWritable();
		try {
			await out.write(data as Uint8Array<ArrayBuffer>);
			await out.close();
		} catch (e) {
			await out.abort?.().catch(() => undefined);
			throw e;
		}
		progress?.(data.length, data.length);
	}

	/** File System Access has no create-only write, so this is not one:
	 *  the name is checked just before writing, and a file another program
	 *  puts there in between can still be replaced. Callers say so. */
	async create(path: string, data: Uint8Array, progress?: Progress) {
		if (await this.entry(path)) throw new Conflict(path);
		await this.write(path, data, progress);
	}

	async mkdir(path: string) {
		const [folder, name] = await this.split(path);
		if (await this.entry(path)) throw new Error(`${path}: already exists`);
		await folder.getDirectoryHandle(name, { create: true });
	}

	async remove(path: string, _dir: boolean) {
		const [folder, name] = await this.split(path);
		await folder.removeEntry(name);
	}

	async rename(from: string, to: string, replace: boolean) {
		const handle = await this.entry(from);
		if (!handle) throw missing(from);
		const there = await this.entry(to);
		if (there && (!replace || there.kind === 'directory' || handle.kind === 'directory')) throw new Error(`${to}: already exists`);
		const [toFolder, toName] = await this.split(to);
		// Only the browser's own move: never a copy and a delete, which could
		// lose what another program writes to the original meanwhile.
		if (!handle.move) throw new Error(`${from}: this browser cannot move or rename this here; copy it and delete the original`);
		await handle.move(toFolder, toName);
	}
}

export class Cancelled extends Error {
	constructor() {
		super('cancelled');
	}
}

/** A file and a folder of one name, where one would replace the other. */
export class FolderInTheWay extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: a folder of that name is there`);
		this.path = path;
	}
}

/** Something is at the target that the person was not asked about
 *  (it appeared after the check): never overwritten. */
export class Conflict extends Error {
	readonly path: string;
	constructor(path: string) {
		super(`${path}: appeared during the copy`);
		this.path = path;
	}
}

export interface CopyOptions {
	/** Target files the person agreed to replace (normalized paths). Any
	 *  other file found at a target stops the copy. */
	replace: ReadonlySet<string>;
	progress?: (path: string, done: number, total: number | null) => void;
	cancelled?: () => boolean;
}

/**
 * Copy a file or folder tree from one Fs to another (or to another place
 * on the same one). Folders that exist at the target are merged into;
 * files there are replaced only when listed in `replace`.
 */
export async function copyTree(from: Fs, src: string, to: Fs, dst: string, options: CopyOptions): Promise<void> {
	if (options.cancelled?.()) throw new Cancelled();
	const self = await from.stat(src);
	if (!self) throw missing(src);
	const dir = self.dir || (self.link && (await from.isDir(src)));
	const there = await to.stat(dst);
	if (there && there.dir !== dir) throw new FolderInTheWay(dst);
	if (dir) {
		if (!there) await to.mkdir(dst);
		for (const entry of await from.list(src)) await copyTree(from, join(src, entry.name), to, join(dst, entry.name), options);
		return;
	}
	const approved = options.replace.has(normalize(dst));
	if (there && !approved) throw new Conflict(dst);
	const data = await from.read(src, (n, total) => options.progress?.(src, n, total));
	const report: Progress = (n, total) => options.progress?.(dst, n, total);
	// A name nobody agreed to replace is only ever created, never
	// overwritten, also if something took it while the source was read.
	if (approved) await to.write(dst, data, report);
	else await to.create(dst, data, report);
}
