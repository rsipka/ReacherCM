<script lang="ts">
	// The full-pane file manager of the web app, as the app's (src/lib/
	// components/explorer/DualPane.svelte): two sides, each showing this
	// server, another open tab's server, or a folder on this computer; F5
	// copy and F6 move between them with the app's dialog, rename, new
	// folder, delete, view, edit and compare, all from the keyboard (or the
	// function key row). A browser that cannot open folders on this
	// computer still uploads into a side and downloads from it.
	import { onMount, tick, untrack } from 'svelte';
	import { t } from '../../../src/lib/i18n';
	import { asFolder } from '#lib/explorer/copy-target.js';
	import { compareFolders } from '#lib/explorer/compare.js';
	import type { WebSftp } from '../lib/ssh';
	import { canPickFolder, join, MAX_TRANSFER, pickFolder, reason, SftpFs, size, type Fs, type FsEntry, type LocalFs } from '../lib/files/fs';
	import { Cancelled, Conflict, destination, FolderInTheWay, IntoItself, NoFolder, removeTree, SameItem, TooBig, transfer } from '../lib/files/ops';
	import { Pane, UP } from '../lib/files/pane.svelte';
	import { fileSources } from '../lib/files/sources.svelte';
	import FilePane from './FilePane.svelte';
	import CopyDialog from './CopyDialog.svelte';
	import TextFile from './TextFile.svelte';
	import CompareFiles from './CompareFiles.svelte';
	import FileModal from './FileModal.svelte';

	interface Props {
		/** The tab's id (its own server is not offered twice). */
		tabId: string;
		/** The session's name. */
		label: string;
		/** Who the tab is logged in as: `user@host:port`. */
		account: string;
		/** The tab's SFTP, opened on first use. */
		openOwn: () => Promise<WebSftp>;
		/** Grows each time the tab is chosen on purpose: the keys come here. */
		focusRequest?: number;
		/** Back to the terminal (F10); none for a files-only session. */
		onterminal?: () => void;
	}
	let { tabId, label, account, openOwn, focusRequest = 0, onterminal }: Props = $props();

	const left = new Pane();
	const right = new Pane();
	let side = $state<'left' | 'right'>('right');
	const here = $derived(side === 'left' ? left : right);
	const there = $derived(side === 'left' ? right : left);
	let root: HTMLDivElement | undefined = $state();
	let picker: HTMLInputElement | undefined = $state();
	/** Where the files picked in `picker` go. */
	let uploadTo: Pane | null = null;

	/** Bottom line: the last action's outcome, or a transfer's progress. */
	let notice = $state('');
	let noticeError = $state(false);
	let working = $state<string | null>(null);
	let stop = false;

	// ---- What each side shows ------------------------------------------------
	let ownFs: SftpFs | null = null;
	let localFs = $state<LocalFs | null>(null);
	/** Other tabs' servers, opened once each. */
	const tabFs = new Map<string, SftpFs>();
	const LOCAL = 'local';
	const LOCAL_PICK = 'local-pick';

	const sources = $derived.by<[string, string][]>(() => {
		const out: [string, string][] = [['own', label]];
		for (const s of fileSources()) if (s.id !== tabId) out.push([`tab:${s.id}`, s.label]);
		out.push([LOCAL, localFs ? t('web.files_local_named', { name: localFs.name }) : t('files.this_computer')]);
		if (localFs && canPickFolder()) out.push([LOCAL_PICK, t('web.files_pick_other')]);
		return out;
	});

	function say(text: string, error = false) {
		notice = text;
		noticeError = error;
	}

	function sftpReason(e: unknown): string {
		const why = reason(e);
		return why === 'sftp_unavailable' ? t('web.files_unavailable') : why;
	}

	async function own(): Promise<SftpFs> {
		ownFs ??= new SftpFs(await openOwn(), account);
		return ownFs;
	}

	async function show(pane: Pane, source: string): Promise<void> {
		try {
			if (source === 'own') {
				await pane.use('own', await own(), label);
			} else if (source.startsWith('tab:')) {
				const id = source.slice(4);
				const found = fileSources().find((s) => s.id === id);
				if (!found) return;
				let fs = tabFs.get(id);
				if (!fs) {
					fs = new SftpFs(await found.open(), found.account);
					tabFs.set(id, fs);
				}
				await pane.use(source, fs, found.label);
			} else if (source === LOCAL_PICK || (source === LOCAL && !localFs && canPickFolder())) {
				const picked = await pickFolder();
				if (picked) localFs = picked;
				else if (source === LOCAL_PICK) return;
				await pane.use(LOCAL, localFs, localFs ? t('web.files_local_named', { name: localFs.name }) : t('files.this_computer'));
			} else {
				await pane.use(LOCAL, localFs, localFs ? t('web.files_local_named', { name: localFs.name }) : t('files.this_computer'));
			}
		} catch (e) {
			pane.error = sftpReason(e);
		}
		focus();
	}

	// A side showing another tab's server goes back to this one when that
	// tab closes.
	$effect(() => {
		const open = new Set(fileSources().map((s) => `tab:${s.id}`));
		for (const pane of [left, right]) {
			const source = pane.source;
			if (source.startsWith('tab:') && !open.has(source)) {
				untrack(() => {
					tabFs.delete(source.slice(4));
					say(t('web.files_source_gone', { name: pane.label }));
					void show(pane, 'own');
				});
			}
		}
	});

	onMount(() => {
		void left.use(LOCAL, null, t('files.this_computer'));
		void show(right, 'own');
	});

	function focus() {
		void tick().then(() => root?.focus({ preventScroll: true }));
	}

	$effect(() => {
		if (focusRequest) untrack(focus);
	});

	// ---- Questions -------------------------------------------------------------
	interface Ask {
		title: string;
		text?: string;
		/** A name to type (its first value). */
		input?: string;
		ok: string;
		danger?: boolean;
		resolve: (value: string | null) => void;
	}
	let asking = $state<Ask | null>(null);
	let askValue = $state('');

	function ask(question: Omit<Ask, 'resolve'>): Promise<string | null> {
		askValue = question.input ?? '';
		return new Promise((resolve) => (asking = { ...question, resolve }));
	}

	function answer(value: string | null) {
		const done = asking;
		asking = null;
		done?.resolve(value);
		focus();
	}

	function selectAll(node: HTMLInputElement) {
		void tick().then(() => {
			node.focus();
			const dot = node.value.lastIndexOf('.');
			node.setSelectionRange(0, dot > 0 ? dot : node.value.length);
		});
	}

	// ---- Copy and move -----------------------------------------------------------
	let dialog = $state<{ move: boolean; items: FsEntry[]; from: Pane; to: Pane; initial: string; error: string; busy: boolean } | null>(null);

	function whatOf(items: FsEntry[]): string {
		return items.length === 1 ? t('files.one_item', { name: items[0].name }) : t('files.n_items', { count: items.length });
	}

	function copyOrMove(move: boolean, rename = false) {
		const from = here;
		const to = there;
		const items = from.picked();
		if (!items.length || working) return;
		if (!from.fs) {
			// This computer without a folder: copy here means upload there.
			if (!move && to.fs) upload(to);
			return;
		}
		if (!to.fs && !rename) {
			if (move) say(t('web.files_move_download'), true);
			else void download(from, items);
			return;
		}
		const initial = rename ? items[0].name : items.length === 1 ? join(to.path, items[0].name) : asFolder('remote', to.path);
		dialog = { move: move || rename, items, from, to, initial, error: '', busy: false };
	}

	function explain(e: unknown): string {
		if (e instanceof TooBig) return t('web.files_too_big', { name: e.file, max: size(MAX_TRANSFER) });
		if (e instanceof SameItem) return t('web.files_same_item', { path: e.path });
		if (e instanceof IntoItself) return t('web.files_into_itself', { path: e.path });
		if (e instanceof NoFolder) return t('files.no_such_folder', { path: e.path });
		if (e instanceof FolderInTheWay) return t('web.files_in_the_way', { path: e.path });
		if (e instanceof Conflict) return t('web.files_conflict', { path: e.path });
		return sftpReason(e);
	}

	async function submitCopy(text: string) {
		if (!dialog || !dialog.from.fs) return;
		const job = dialog;
		const fromFs = job.from.fs!;
		const dest = destination(text, job.from.path, job.to.path);
		if (!dest) return;
		const toPane = dest.here ? job.from : job.to;
		const toFs = toPane.fs;
		if (!toFs) return;
		let dir = dest.dir;
		let name = dest.name;
		if (job.items.length > 1 && name) {
			dir = join(dir, name);
			name = undefined;
		}
		job.busy = true;
		job.error = '';
		stop = false;
		working = '';
		try {
			const result = await transfer({
				from: fromFs,
				fromDir: job.from.path,
				items: job.items,
				to: toFs,
				toDir: dir,
				name,
				move: job.move,
				confirmOverwrite: async (names) =>
					(await ask({
						title: t('files.overwrite'),
						text: `${t('files.overwrite_confirm', { count: names.length, to: dir })}\n${names.slice(0, 8).join(', ')}${names.length > 8 ? ', …' : ''}`,
						ok: t('files.overwrite'),
						danger: true
					})) !== null,
				progress: (path, done, total) => (working = total ? t('web.files_progress', { name: path, done: size(done), total: size(total) }) : `${path}: ${size(done)}`),
				cancelled: () => stop
			});
			if (result.declined) {
				job.busy = false;
				working = null;
				return;
			}
			dialog = null;
			if (result.copiedOnly) {
				// The originals stay, marked, for F8 if they should go.
				job.from.marks.clear();
				for (const n of result.done) job.from.marks.add(n);
				say(t('web.files_move_copied', { what: whatOf(job.items), to: toPane.label }));
			} else {
				for (const n of result.done) job.from.marks.delete(n);
				say(job.move ? t('web.files_moved', { what: whatOf(job.items) }) : t('web.files_copied', { what: whatOf(job.items) }));
			}
			await refreshBoth(job.items.length === 1 && name ? name : undefined, toPane);
		} catch (e) {
			if (e instanceof Cancelled) {
				dialog = null;
				say(t('web.files_cancelled'), true);
				await refreshBoth();
			} else if (dialog === job) {
				job.error = explain(e);
				job.busy = false;
				await refreshBoth();
			}
		} finally {
			working = null;
			focus();
		}
	}

	async function refreshBoth(select?: string, on?: Pane) {
		await Promise.all([left, right].map((p) => (p.fs ? p.refresh(p === on ? select : undefined) : undefined)));
	}

	// ---- Uploads and downloads (this computer without a folder) ---------------
	function upload(to: Pane) {
		uploadTo = to;
		picker?.click();
	}

	async function uploadFiles(to: Pane, files: File[]) {
		const fs = to.fs;
		if (!fs || working) return;
		const big = files.find((f) => f.size > MAX_TRANSFER);
		if (big) {
			say(t('web.files_too_big', { name: big.name, max: size(MAX_TRANSFER) }), true);
			return;
		}
		const clashes = files.filter((f) => to.entries.some((e) => e.name === f.name)).map((f) => f.name);
		if (clashes.some((n) => to.entries.find((e) => e.name === n)?.dir)) {
			say(t('web.files_in_the_way', { path: join(to.path, clashes.find((n) => to.entries.find((e) => e.name === n)?.dir)!) }), true);
			return;
		}
		if (clashes.length) {
			const ok = await ask({
				title: t('files.overwrite'),
				text: `${t('files.overwrite_confirm', { count: clashes.length, to: to.path })}\n${clashes.slice(0, 8).join(', ')}`,
				ok: t('files.overwrite'),
				danger: true
			});
			if (ok === null) return;
		}
		stop = false;
		working = '';
		let done = 0;
		try {
			for (const file of files) {
				if (stop) throw new Cancelled();
				const data = new Uint8Array(await file.arrayBuffer());
				// Only a name you agreed to replace is overwritten; any other is
				// created, and one that appeared meanwhile stops the upload.
				const write = clashes.includes(file.name) ? fs.write.bind(fs) : fs.create.bind(fs);
				await write(join(to.path, file.name), data, (n, total) => (working = t('web.files_progress', { name: file.name, done: size(n), total: size(total ?? n) })));
				done++;
			}
			say(t('web.files_uploaded', { count: done }));
		} catch (e) {
			say(e instanceof Cancelled ? t('web.files_cancelled') : e instanceof Conflict ? t('web.files_conflict', { path: e.path }) : t('web.files_error', { reason: sftpReason(e) }), true);
		} finally {
			working = null;
			await to.refresh(files.length === 1 ? files[0].name : undefined);
			focus();
		}
	}

	async function download(from: Pane, items: FsEntry[]) {
		const fs = from.fs;
		if (!fs || working) return;
		const folders = items.filter((e) => e.dir);
		const files = items.filter((e) => !e.dir);
		const big = files.find((f) => f.size > MAX_TRANSFER);
		if (big) {
			say(t('web.files_too_big', { name: big.name, max: size(MAX_TRANSFER) }), true);
			return;
		}
		stop = false;
		working = '';
		try {
			for (const entry of files) {
				if (stop) throw new Cancelled();
				const data = await fs.read(from.full(entry), (n, total) => (working = total ? t('web.files_progress', { name: entry.name, done: size(n), total: size(total) }) : `${entry.name}: ${size(n)}`));
				const url = URL.createObjectURL(new Blob([data as Uint8Array<ArrayBuffer>]));
				const a = document.createElement('a');
				a.href = url;
				a.download = entry.name;
				a.click();
				setTimeout(() => URL.revokeObjectURL(url), 10_000);
			}
			if (folders.length) say(t('web.files_folders_not_downloaded', { names: folders.map((f) => f.name).join(', ') }), true);
			else say(t('web.files_downloaded', { count: files.length }));
		} catch (e) {
			say(e instanceof Cancelled ? t('web.files_cancelled') : t('web.files_error', { reason: sftpReason(e) }), true);
		} finally {
			working = null;
			focus();
		}
	}

	// ---- New folder, new file, delete ------------------------------------------
	async function mkdir() {
		const pane = here;
		if (!pane.fs) return;
		const name = (await ask({ title: t('explorer.new_folder'), input: '', ok: t('explorer.new_folder') }))?.trim();
		if (!name) return;
		try {
			await pane.fs.mkdir(join(pane.path, name));
			say('');
		} catch (e) {
			say(t('web.files_error', { reason: sftpReason(e) }), true);
		}
		await pane.refresh(name.split('/')[0]);
	}

	async function newFile() {
		const pane = here;
		if (!pane.fs) return;
		const name = (await ask({ title: t('explorer.new_file'), input: '', ok: t('explorer.new_file') }))?.trim();
		if (!name) return;
		const path = join(pane.path, name);
		try {
			await pane.fs.create(path, new Uint8Array()).catch((e) => {
				if (!(e instanceof Conflict)) throw e;
			});
		} catch (e) {
			say(t('web.files_error', { reason: sftpReason(e) }), true);
			return;
		}
		await pane.refresh(name);
		await openText(pane, pane.current, true);
	}

	async function remove() {
		const pane = here;
		const fs = pane.fs;
		const items = pane.picked();
		if (!fs || !items.length || working) return;
		const ok = await ask({ title: t('explorer.delete'), text: t('files.delete_confirm', { what: whatOf(items), where: pane.label }), ok: t('explorer.delete'), danger: true });
		if (ok === null) return;
		stop = false;
		working = '';
		try {
			for (const item of items) {
				working = item.name;
				await removeTree(fs, pane.full(item), item.dir && !item.link, () => stop);
				pane.marks.delete(item.name);
			}
			say(t('web.files_deleted', { what: whatOf(items) }));
		} catch (e) {
			say(e instanceof Cancelled ? t('web.files_cancelled') : t('web.files_error', { reason: sftpReason(e) }), true);
		} finally {
			working = null;
			await refreshBoth();
			focus();
		}
	}

	// ---- View, edit, compare ------------------------------------------------------
	/** Text files larger than this are not shown in the page. */
	const TEXT_MAX = 16 * 1024 * 1024;

	let text = $state<{ name: string; path: string; text: string; edit: boolean; canEdit: boolean; crlf: boolean; pane: Pane; fs: Fs } | null>(null);
	let compare = $state<{ left: { label: string; text: string }; right: { label: string; text: string } } | null>(null);

	/** A file's text, or why it can't be shown. */
	async function readText(fs: Fs, path: string, entry: FsEntry): Promise<string | { error: string }> {
		if (entry.size > TEXT_MAX) return { error: t('web.files_text_too_big', { name: entry.name, max: size(TEXT_MAX) }) };
		const data = await fs.read(path);
		if (data.subarray(0, 8000).includes(0)) return { error: t('web.files_binary', { name: entry.name }) };
		return new TextDecoder().decode(data);
	}

	async function openText(pane: Pane, entry: FsEntry | null, edit: boolean) {
		const fs = pane.fs;
		if (!fs || !entry || entry.name === UP) return;
		const path = pane.full(entry);
		if (entry.dir || (entry.link && (await fs.isDir(path).catch(() => false)))) return;
		try {
			const got = await readText(fs, path, entry);
			if (typeof got !== 'string') {
				say(got.error, true);
				return;
			}
			const crlf = got.includes('\r\n');
			text = { name: entry.name, path, text: crlf ? got.replace(/\r\n/g, '\n') : got, edit, canEdit: true, crlf, pane, fs };
		} catch (e) {
			say(t('files.view_failed', { name: entry.name, error: sftpReason(e) }), true);
		}
	}

	async function saveText(value: string): Promise<string | null> {
		const open = text;
		if (!open) return null;
		try {
			const out = open.crlf ? value.replace(/\r?\n/g, '\r\n') : value;
			await open.fs.write(open.path, new TextEncoder().encode(out));
			if (open.pane.fs === open.fs) void open.pane.refresh();
			return null;
		} catch (e) {
			return t('web.files_error', { reason: sftpReason(e) });
		}
	}

	/** Two files to compare: two marked on this side, else the cursor's and
	 *  the other side's file of the same name, else the other side's cursor. */
	function comparePair(): [Pane, FsEntry, Pane, FsEntry] | null {
		const marked = here.picked().filter((e) => !e.dir);
		if (here.marks.size === 2 && marked.length === 2) return [here, marked[0], here, marked[1]];
		const a = here.current;
		if (!a || a.dir || a.name === UP || !there.fs) return null;
		const same = there.entries.find((e) => e.name === a.name && !e.dir);
		const b = same ?? (there.current && !there.current.dir && there.current.name !== UP ? there.current : null);
		if (!b) return null;
		return side === 'left' ? [here, a, there, b] : [there, b, here, a];
	}

	async function compareFiles() {
		const pair = comparePair();
		if (!pair) {
			say(t('files.compare_need_files'), true);
			return;
		}
		const [pa, a, pb, b] = pair;
		try {
			const [ta, tb] = await Promise.all([readText(pa.fs!, pa.full(a), a), readText(pb.fs!, pb.full(b), b)]);
			if (typeof ta !== 'string' || typeof tb !== 'string') {
				say((typeof ta !== 'string' ? ta : (tb as { error: string })).error, true);
				return;
			}
			compare = { left: { label: `${pa.label}: ${pa.full(a)}`, text: ta }, right: { label: `${pb.label}: ${pb.full(b)}`, text: tb } };
		} catch (e) {
			say(t('web.files_error', { reason: sftpReason(e) }), true);
		}
	}

	function compareDirs() {
		if (!left.fs || !right.fs) return;
		const map = (p: Pane) => p.entries.map((e) => ({ name: e.name, path: e.name, isDirectory: e.dir, size: e.size, modified: e.mtime ?? 0 }));
		const diff = compareFolders(map(left), map(right));
		left.marks.clear();
		right.marks.clear();
		for (const n of diff.left) left.marks.add(n);
		for (const n of diff.right) right.marks.add(n);
		say(diff.left.length || diff.right.length ? t('web.files_folders_differ', { left: diff.left.length, right: diff.right.length }) : t('files.folders_same', { count: diff.same }));
	}

	// ---- Opening and keys -------------------------------------------------------
	async function openEntry(pane: Pane, entry: FsEntry | null) {
		if (!entry || !pane.fs) return;
		if (entry.name === UP) {
			await pane.up();
			return;
		}
		const path = pane.full(entry);
		if (entry.dir || (entry.link && (await pane.fs.isDir(path).catch(() => false)))) {
			await pane.open(path);
			return;
		}
		await openText(pane, entry, false);
	}

	let jumpText = '';
	let jumpAt = 0;
	const PAGE = 15;

	function keydown(e: KeyboardEvent) {
		const target = e.target as HTMLElement;
		if (target.closest('input, textarea, select') || dialog || asking || text || compare) return;
		const pane = here;
		const key = e.key;
		const plain = !e.ctrlKey && !e.metaKey && !e.altKey;
		let handled = true;
		if (key === 'Tab' && plain) side = side === 'left' ? 'right' : 'left';
		else if (key === 'ArrowDown') pane.move(pane.cursor + 1);
		else if (key === 'ArrowUp') pane.move(pane.cursor - 1);
		else if (key === 'PageDown') pane.move(pane.cursor + PAGE);
		else if (key === 'PageUp') pane.move(pane.cursor - PAGE);
		else if (key === 'Home') pane.move(0);
		else if (key === 'End') pane.move(pane.rows.length - 1);
		else if (key === 'Enter') void openEntry(pane, pane.current);
		else if (key === 'Backspace' && plain) void pane.up();
		else if ((key === 'Insert' || key === ' ') && plain) {
			pane.toggleMark();
			pane.move(pane.cursor + 1);
		} else if ((e.ctrlKey || e.metaKey) && key.toLowerCase() === 'a') pane.markAll();
		else if ((e.ctrlKey || e.metaKey) && key.toLowerCase() === 'r') void pane.refresh();
		else if (key === 'F2' || (key === 'F6' && e.shiftKey)) copyOrMove(true, true);
		else if (key === 'F3') void openText(pane, pane.current, false);
		else if (key === 'F4' && e.shiftKey) void newFile();
		else if (key === 'F4') void openText(pane, pane.current, true);
		else if (key === 'F5') copyOrMove(false);
		else if (key === 'F6') copyOrMove(true);
		else if (key === 'F7') void mkdir();
		else if (key === 'F8' || key === 'Delete') void remove();
		else if (key === 'F9' && e.shiftKey) void compareFiles();
		else if (key === 'F9') compareDirs();
		else if (key === 'F10' && onterminal) onterminal();
		else if (key === 'Escape' && working) stop = true;
		else if (plain && key.length === 1 && key !== ' ') {
			const now = Date.now();
			jumpText = now - jumpAt > 1000 ? key : jumpText + key;
			jumpAt = now;
			if (!pane.jump(jumpText)) pane.jump(key);
		} else handled = false;
		if (handled) {
			e.preventDefault();
			e.stopPropagation();
		}
	}

	type FKey = { key: string; label: string; run: () => void; off?: boolean };
	const fkeys = $derived<FKey[]>([
		{ key: 'F2', label: t('explorer.rename'), run: () => copyOrMove(true, true), off: !here.fs },
		{ key: 'F3', label: t('files.view'), run: () => void openText(here, here.current, false), off: !here.fs },
		{ key: 'F4', label: t('explorer.edit'), run: () => void openText(here, here.current, true), off: !here.fs },
		{ key: 'F5', label: t('files.copy'), run: () => copyOrMove(false) },
		{ key: 'F6', label: t('files.move'), run: () => copyOrMove(true), off: !here.fs || !there.fs },
		{ key: 'F7', label: t('explorer.new_folder'), run: () => void mkdir(), off: !here.fs },
		{ key: 'F8', label: t('explorer.delete'), run: () => void remove(), off: !here.fs },
		{ key: 'F9', label: t('files.compare'), run: compareDirs, off: !left.fs || !right.fs },
		{ key: '⇧F9', label: t('files.compare_files'), run: () => void compareFiles(), off: !here.fs },
		...(onterminal ? [{ key: 'F10', label: t('files.terminal'), run: onterminal }] : [])
	]);
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class="dual" bind:this={root} tabindex="0" role="application" aria-label={t('web.files')} onkeydown={keydown}>
	<div class="switch" role="tablist">
		<button role="tab" aria-selected={side === 'left'} class:on={side === 'left'} onclick={() => (side = 'left')}>{left.label}</button>
		<button role="tab" aria-selected={side === 'right'} class:on={side === 'right'} onclick={() => (side = 'right')}>{right.label}</button>
	</div>
	<div class="sides">
		{#each [['left', left], ['right', right]] as [name, pane] (name)}
			{@const p = pane as Pane}
			{@const other = (p === left ? right : left) as Pane}
			<div class="side" class:shown={side === name}>
				<FilePane
					pane={p}
					active={side === name}
					{sources}
					onpick={(source) => void show(p, source)}
					onactivate={() => {
						side = name as 'left' | 'right';
						if (!(document.activeElement as HTMLElement | null)?.closest('input, select')) focus();
					}}
					onopen={(entry) => void openEntry(p, entry)}
					ondropfiles={(files) => void uploadFiles(p, files)}
				>
					{#snippet browser()}
						<div class="local">
							<p>{t('web.files_local_intro')}</p>
							{#if canPickFolder()}
								<button class="primary" onclick={() => void show(p, LOCAL_PICK)}>{t('web.files_pick_folder')}</button>
							{:else}
								<p class="muted">{t('web.files_no_folder_access')}</p>
							{/if}
							{#if other.fs}
								<button onclick={() => upload(other)}>{t('web.files_upload_to', { where: other.label })}</button>
								<p class="muted">{t('web.files_download_hint')}</p>
							{/if}
						</div>
					{/snippet}
				</FilePane>
			</div>
		{/each}
	</div>
	<div class="status">
		{#if working !== null}
			<span class="muted">{working || t('web.loading')}</span>
			<button onclick={() => (stop = true)}>{t('web.cancel')}</button>
		{:else if notice}
			<span class:error={noticeError}>{notice}</span>
		{:else}
			<span class="muted">{t('files.keys_hint_files')}</span>
		{/if}
		<span class="spacer"></span>
		{#if here.fs && !there.fs}
			<button onclick={() => void download(here, here.picked())} disabled={!here.picked().length}>{t('files.download')}</button>
		{/if}
		{#if here.fs}
			<button onclick={() => upload(here)}>{t('files.upload')}</button>
		{/if}
	</div>
	<div class="fkeys">
		{#each fkeys as f (f.key)}
			<button onclick={() => (f.run(), focus())} disabled={f.off || !!working} title={`${f.key} ${f.label}`}><kbd>{f.key}</kbd> {f.label}</button>
		{/each}
	</div>
	<input
		type="file"
		multiple
		hidden
		bind:this={picker}
		onchange={(e) => {
			const input = e.currentTarget as HTMLInputElement;
			const files = Array.from(input.files ?? []);
			input.value = '';
			if (files.length && uploadTo) void uploadFiles(uploadTo, files);
		}}
	/>
</div>

{#if dialog}
	{@const one = dialog.items.length === 1 ? dialog.items[0] : null}
	<CopyDialog
		move={dialog.move}
		items={dialog.items}
		path={one ? dialog.from.full(one) : ''}
		from={dialog.from.label}
		to={dialog.to.label}
		initial={dialog.initial}
		error={dialog.error}
		busy={dialog.busy}
		onsubmit={submitCopy}
		oncancel={() => {
			if (dialog?.busy) stop = true;
			else {
				dialog = null;
				focus();
			}
		}}
	/>
{/if}

{#if asking}
	<FileModal title={asking.title} onclose={() => answer(null)}>
		<form
			class="ask"
			onsubmit={(e) => {
				e.preventDefault();
				answer(asking?.input !== undefined ? askValue : '');
			}}
		>
			{#if asking.text}<p class="pre">{asking.text}</p>{/if}
			{#if asking.input !== undefined}
				<input bind:value={askValue} use:selectAll spellcheck="false" autocomplete="off" aria-label={asking.title} />
			{/if}
			<div class="actions">
				<button type="button" onclick={() => answer(null)}>{t('web.cancel')}</button>
				<!-- svelte-ignore a11y_autofocus -->
				<button type="submit" class:primary={!asking.danger} class:danger={asking.danger} autofocus={asking.input === undefined} disabled={asking.input !== undefined && !askValue.trim()}>{asking.ok}</button>
			</div>
		</form>
	</FileModal>
{/if}

{#if text}
	<TextFile
		name={text.name}
		path={text.path}
		text={text.text}
		edit={text.edit}
		canEdit={text.canEdit}
		onsave={saveText}
		onclose={() => {
			text = null;
			focus();
		}}
	/>
{/if}

{#if compare}
	<CompareFiles
		left={compare.left}
		right={compare.right}
		onclose={() => {
			compare = null;
			focus();
		}}
	/>
{/if}

<style>
	.dual {
		display: flex;
		flex-direction: column;
		gap: 6px;
		height: 100%;
		min-height: 0;
		outline: none;
	}
	.sides {
		flex: 1;
		min-height: 0;
		display: flex;
		gap: 6px;
	}
	.side {
		flex: 1;
		min-width: 0;
		display: flex;
	}
	.switch {
		display: none;
	}
	.status {
		display: flex;
		gap: 8px;
		align-items: center;
		font-size: 12px;
		min-height: 26px;
	}
	.status span:first-child {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.status button {
		padding: 2px 10px;
	}
	.spacer {
		flex: 1;
	}
	.fkeys {
		display: flex;
		gap: 4px;
		flex-wrap: wrap;
	}
	.fkeys button {
		padding: 2px 8px;
		font-size: 12px;
	}
	kbd {
		font-family: ui-monospace, monospace;
		font-size: 11px;
		color: var(--accent);
	}
	.local {
		display: flex;
		flex-direction: column;
		gap: 10px;
		align-items: flex-start;
	}
	.local p {
		margin: 0;
	}
	.ask {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.pre {
		white-space: pre-line;
		margin: 0;
		overflow-wrap: anywhere;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
	.danger {
		color: var(--danger);
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
	}
	button.on {
		border-color: var(--accent);
	}
	/* A phone: one side at a time, switched above. */
	@media (max-width: 700px) {
		.switch {
			display: flex;
			gap: 4px;
		}
		.switch button {
			flex: 1;
			overflow: hidden;
			text-overflow: ellipsis;
			white-space: nowrap;
		}
		.side {
			display: none;
		}
		.side.shown {
			display: flex;
		}
	}
</style>
