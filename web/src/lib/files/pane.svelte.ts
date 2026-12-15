// One side of the web file manager: which tree it shows (this server,
// another open tab's server, or a folder on this computer), its folder,
// the cursor and the marked names, as the app's full-pane file manager
// keeps them (src/lib/explorer/pane.svelte.ts).

import { SvelteSet } from 'svelte/reactivity';
import { join, normalize, parent, reason, sortEntries, type Fs, type FsEntry } from './fs';

/** The `..` row at the top of every folder but the root. */
export const UP = '..';

export class Pane {
	/** What this pane shows: 'own' (the tab's server), 'tab:<id>' (another
	 *  tab's), 'local' (this computer). */
	source = $state<string>('own');
	/** null: this computer without a picked folder (uploads and downloads only). */
	fs = $state<Fs | null>(null);
	label = $state('');
	path = $state('/');
	entries = $state<FsEntry[]>([]);
	cursor = $state(0);
	marks = new SvelteSet<string>();
	busy = $state(false);
	error = $state('');
	/** A path typed into the bar, until it is opened. */
	typed = $state<string | null>(null);

	/** The rows shown: `..` first below the root. */
	rows = $derived<FsEntry[]>(this.path === '/' ? this.entries : [{ name: UP, dir: true, link: false, size: 0, mtime: null }, ...this.entries]);
	current = $derived<FsEntry | null>(this.rows[this.cursor] ?? null);

	/** Show `fs` (or no tree), starting in its home folder. */
	async use(source: string, fs: Fs | null, label: string): Promise<void> {
		this.source = source;
		this.fs = fs;
		this.label = label;
		this.entries = [];
		this.marks.clear();
		this.error = '';
		this.path = '/';
		if (!fs) return;
		let home = '/';
		try {
			home = await fs.home();
		} catch {
			// The root, then.
		}
		await this.open(home);
	}

	/** Open a folder; on failure the pane stays where it was and says why. */
	async open(path: string, select?: string): Promise<boolean> {
		if (!this.fs) return false;
		const fs = this.fs;
		const to = normalize(path);
		this.busy = true;
		try {
			const list = sortEntries(await fs.list(to));
			if (fs !== this.fs) return false;
			const changed = to !== this.path;
			this.entries = list;
			this.path = to;
			this.typed = null;
			this.error = '';
			if (changed) this.marks.clear();
			else for (const name of [...this.marks]) if (!list.some((e) => e.name === name)) this.marks.delete(name);
			const at = select ? this.rows.findIndex((e) => e.name === select) : -1;
			this.cursor = at >= 0 ? at : changed ? 0 : Math.min(this.cursor, Math.max(0, this.rows.length - 1));
			return true;
		} catch (e) {
			this.error = reason(e);
			return false;
		} finally {
			this.busy = false;
		}
	}

	/** Read the folder again, keeping the cursor on the same name. */
	refresh(select?: string): Promise<boolean> {
		return this.open(this.path, select ?? this.current?.name);
	}

	/** One folder up, with the cursor on the folder it came from. */
	up(): Promise<boolean> {
		if (this.path === '/') return Promise.resolve(false);
		const from = this.path.slice(this.path.lastIndexOf('/') + 1);
		return this.open(parent(this.path), from);
	}

	/** The full path of a row. */
	full(entry: FsEntry): string {
		return join(this.path, entry.name);
	}

	/** What an action works on: the marked entries, else the cursor's. */
	picked(): FsEntry[] {
		if (this.marks.size) return this.entries.filter((e) => this.marks.has(e.name));
		const at = this.current;
		return at && at.name !== UP ? [at] : [];
	}

	toggleMark(entry: FsEntry | null = this.current): void {
		if (!entry || entry.name === UP) return;
		if (this.marks.has(entry.name)) this.marks.delete(entry.name);
		else this.marks.add(entry.name);
	}

	markAll(): void {
		const all = this.entries.every((e) => this.marks.has(e.name));
		this.marks.clear();
		if (!all) for (const e of this.entries) this.marks.add(e.name);
	}

	move(to: number): void {
		this.cursor = Math.max(0, Math.min(this.rows.length - 1, to));
	}

	/** Type-to-jump: the next row from the cursor whose name starts with `prefix`. */
	jump(prefix: string): boolean {
		const p = prefix.toLowerCase();
		const n = this.rows.length;
		for (let i = 0; i < n; i++) {
			const at = (this.cursor + i) % n;
			if (this.rows[at].name !== UP && this.rows[at].name.toLowerCase().startsWith(p)) {
				this.cursor = at;
				return true;
			}
		}
		return false;
	}
}
