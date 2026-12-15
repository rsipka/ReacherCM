<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import type { WebS3, WebSftp } from './lib/ssh';

	interface Props {
		/** Where the files are: an SSH server's SFTP, or an S3 store. */
		sftp: WebSftp | WebS3;
		/** S3: a folder's delete takes all in it, and files have share links. */
		s3?: boolean;
	}
	let { sftp, s3 = false }: Props = $props();

	interface Entry {
		name: string;
		dir: boolean;
		link: boolean;
		size: number;
		mtime: number | null;
		permissions: number | null;
	}

	let path = $state('/');
	let entries = $state<Entry[]>([]);
	let selected = $state<string | null>(null);
	let busy = $state(false);
	let error = $state('');
	let status = $state('');
	let dragging = $state(false);
	let picker: HTMLInputElement | undefined = $state();

	/** Files pass through the page's memory whole: keep them to a size a tab can hold. */
	const MAX_TRANSFER = 512 * 1024 * 1024;

	function join(dir: string, name: string): string {
		return dir.endsWith('/') ? `${dir}${name}` : `${dir}/${name}`;
	}

	function parent(dir: string): string {
		const cut = dir.replace(/\/+$/, '').lastIndexOf('/');
		return cut <= 0 ? '/' : dir.slice(0, cut);
	}

	function reason(e: unknown): string {
		return (e instanceof Error ? e.message : String(e)).replace(/^sftp: /, '');
	}

	/** `work`, with `busy` on while it runs. A failure is shown unless an
	 *  earlier one of the same action already is: each action the person
	 *  starts clears the message first (see `start`), so the listing read
	 *  again after a failed upload or rename keeps that failure visible. */
	async function run<T>(work: () => Promise<T>): Promise<T | undefined> {
		busy = true;
		try {
			return await work();
		} catch (e) {
			error ||= t('web.files_error', { reason: reason(e) });
			return undefined;
		} finally {
			busy = false;
		}
	}

	/** A new action: the last one's message goes. */
	function start() {
		error = '';
	}

	/** Open a folder (the person's own navigation). */
	async function go(to: string) {
		start();
		await list(to);
	}

	/** The current folder read again after an action, keeping its message. */
	function refresh() {
		return list(path);
	}

	async function list(to: string) {
		await run(async () => {
			const list = (await sftp.list(to)) as Entry[];
			list.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name));
			entries = list;
			path = to;
			selected = null;
		});
	}

	onMount(async () => {
		const home = await run(() => sftp.realpath('.'));
		await go(home || '/');
	});

	async function openEntry(entry: Entry) {
		const full = join(path, entry.name);
		if (entry.dir || (entry.link && (await run(() => sftp.isDir(full))))) {
			await go(full);
			return;
		}
		await download(entry);
	}

	function size(bytes: number): string {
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

	function when(mtime: number | null): string {
		return mtime ? new Date(mtime * 1000).toLocaleString() : '';
	}

	function report(name: string) {
		return (done: number, total: number | null) => {
			status = total ? t('web.files_progress', { name, done: size(done), total: size(total) }) : `${name}: ${size(done)}`;
		};
	}

	async function download(entry: Entry) {
		start();
		if (entry.size > MAX_TRANSFER) {
			error = t('web.files_too_big', { name: entry.name, max: size(MAX_TRANSFER) });
			return;
		}
		const data = await run(() => sftp.download(join(path, entry.name), report(entry.name)));
		status = '';
		if (!data) return;
		const url = URL.createObjectURL(new Blob([data as Uint8Array<ArrayBuffer>]));
		const a = document.createElement('a');
		a.href = url;
		a.download = entry.name;
		a.click();
		setTimeout(() => URL.revokeObjectURL(url), 10_000);
	}

	async function upload(files: FileList | File[]) {
		start();
		for (const file of Array.from(files)) {
			if (file.size > MAX_TRANSFER) {
				error = t('web.files_too_big', { name: file.name, max: size(MAX_TRANSFER) });
				break;
			}
			const there = entries.find((e) => e.name === file.name && !e.dir);
			if (there && !confirm(t('web.files_replace_confirm', { name: file.name }))) continue;
			const data = new Uint8Array(await file.arrayBuffer());
			const ok = await run(async () => {
				await sftp.upload(join(path, file.name), data, report(file.name));
				return true;
			});
			if (!ok) break;
		}
		status = '';
		await refresh();
	}

	async function mkdir() {
		const name = prompt(t('web.files_folder_name'))?.trim();
		if (!name) return;
		start();
		await run(() => sftp.mkdir(join(path, name)));
		await refresh();
	}

	async function rename(entry: Entry) {
		const name = prompt(t('web.files_rename_to'), entry.name)?.trim();
		if (!name || name === entry.name) return;
		start();
		// S3 can hold a file and a folder of the same name: say which.
		const from = join(path, entry.name);
		const to = join(path, name);
		await run(() => (s3 ? (sftp as WebS3).rename(from, to, entry.dir) : (sftp as WebSftp).rename(from, to)));
		await refresh();
	}

	async function remove(entry: Entry) {
		const ask = entry.dir ? (s3 ? 'web.s3_delete_folder_confirm' : 'web.files_delete_folder_confirm') : 'web.files_delete_confirm';
		if (!confirm(t(ask, { name: entry.name }))) return;
		start();
		await run(() => sftp.remove(join(path, entry.name), entry.dir));
		await refresh();
	}

	/** S3: copy a link anyone can download the file with, for a while. */
	async function shareLink(entry: Entry, seconds: number) {
		start();
		try {
			const link = (sftp as WebS3).presign(join(path, entry.name), seconds);
			await navigator.clipboard.writeText(link);
			status = t('s3.link_copied', { name: entry.name });
		} catch (e) {
			error = t('web.files_error', { reason: reason(e) });
		}
	}

	function drop(event: DragEvent) {
		event.preventDefault();
		dragging = false;
		if (event.dataTransfer?.files.length) void upload(event.dataTransfer.files);
	}

	function pathSubmit(event: SubmitEvent) {
		event.preventDefault();
		void go(path.trim() || '/');
	}

	/** A row's key: S3 can list a file and a folder of the same name. */
	const rowKey = (e: Entry) => `${e.dir ? 'd' : 'f'}:${e.name}`;
	const current = $derived(entries.find((e) => rowKey(e) === selected) ?? null);
</script>

<div
	class="files"
	class:dragging
	role="region"
	aria-label={t('web.files')}
	ondragover={(e) => {
		e.preventDefault();
		dragging = true;
	}}
	ondragleave={() => (dragging = false)}
	ondrop={drop}
>
	<form class="bar" onsubmit={pathSubmit}>
		<button type="button" onclick={() => go(parent(path))} disabled={busy || path === '/'} title={t('web.files_up')} aria-label={t('web.files_up')}>↑</button>
		<input class="path" bind:value={path} aria-label={t('web.files_path')} spellcheck="false" />
		<button type="button" onclick={() => go(path)} disabled={busy}>{t('web.refresh')}</button>
	</form>
	<div class="bar">
		<button onclick={() => picker?.click()} disabled={busy}>{t('web.files_upload')}</button>
		<button onclick={mkdir} disabled={busy}>{t('web.files_new_folder')}</button>
		<span class="spacer"></span>
		{#if current}
			{#if !current.dir}<button onclick={() => download(current)} disabled={busy}>{t('web.files_download')}</button>{/if}
			{#if s3 && !current.dir}
				<select
					class="share"
					aria-label={t('web.s3_share')}
					value=""
					onchange={(e) => {
						const seconds = Number(e.currentTarget.value);
						e.currentTarget.value = '';
						if (seconds) void shareLink(current, seconds);
					}}
				>
					<option value="">{t('web.s3_share')}</option>
					<option value="3600">{t('s3.share_hour')}</option>
					<option value="86400">{t('s3.share_day')}</option>
					<option value="604800">{t('s3.share_week')}</option>
				</select>
			{/if}
			<button onclick={() => rename(current)} disabled={busy}>{t('web.files_rename')}</button>
			<button class="danger" onclick={() => remove(current)} disabled={busy}>{t('web.files_delete')}</button>
		{/if}
		<input type="file" multiple hidden bind:this={picker} onchange={(e) => {
			const input = e.currentTarget as HTMLInputElement;
			if (input.files?.length) void upload(input.files);
			input.value = '';
		}} />
	</div>
	{#if error}<p class="error">{error}</p>{/if}
	{#if status}<p class="muted">{status}</p>{/if}
	<div class="list">
		<table>
			<thead>
				<tr>
					<th>{t('web.col_name')}</th>
					<th class="num">{t('web.files_col_size')}</th>
					<th>{t('web.files_col_modified')}</th>
				</tr>
			</thead>
			<tbody>
				{#each entries as entry (rowKey(entry))}
					<tr
						class:selected={selected === rowKey(entry)}
						onclick={() => (selected = rowKey(entry))}
						ondblclick={() => openEntry(entry)}
						onkeydown={(e) => {
							if (e.key === 'Enter') void openEntry(entry);
						}}
						tabindex="0"
					>
						<td class="name">{entry.dir ? '📁' : entry.link ? '🔗' : '📄'} {entry.name}</td>
						<td class="num">{entry.dir ? '' : size(entry.size)}</td>
						<td class="muted">{when(entry.mtime)}</td>
					</tr>
				{/each}
			</tbody>
		</table>
		{#if entries.length === 0 && !busy && !error}
			<p class="muted">{t('web.files_empty')}</p>
		{/if}
	</div>
	<p class="muted hint">{t('web.files_drop')}</p>
</div>

<style>
	.files {
		display: flex;
		flex-direction: column;
		gap: 6px;
		height: 100%;
		min-height: 0;
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 8px;
		background: var(--bg-2);
	}
	.files.dragging {
		border-color: var(--accent);
	}
	.bar {
		display: flex;
		gap: 6px;
		align-items: center;
		flex-wrap: wrap;
	}
	.bar button {
		padding: 3px 10px;
	}
	.path {
		flex: 1;
		min-width: 120px;
		font-family: ui-monospace, monospace;
	}
	.spacer {
		flex: 1;
	}
	.list {
		flex: 1;
		overflow: auto;
		min-height: 0;
	}
	table {
		width: 100%;
		border-collapse: collapse;
	}
	th,
	td {
		text-align: left;
		padding: 4px 6px;
		border-bottom: 1px solid var(--border);
		white-space: nowrap;
	}
	th {
		font-size: 12px;
		color: var(--text-2);
		position: sticky;
		top: 0;
		background: var(--bg-2);
	}
	tr {
		cursor: default;
	}
	tr.selected td {
		background: var(--bg-3);
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		max-width: 260px;
	}
	.num {
		text-align: right;
	}
	.muted {
		color: var(--text-2);
		margin: 0;
	}
	.error {
		color: var(--danger);
		margin: 0;
	}
	.danger {
		color: var(--danger);
	}
	.hint {
		font-size: 12px;
	}
</style>
