<script lang="ts">
	// One side of the file manager: its source picker, folder bar, and the
	// listing with cursor and marks. Keys are DualFiles' (it knows both sides).
	import { tick } from 'svelte';
	import { t } from '../../../src/lib/i18n';
	import { size, type FsEntry } from '../lib/files/fs';
	import { UP, type Pane } from '../lib/files/pane.svelte';

	interface Props {
		pane: Pane;
		/** The side the keys work on. */
		active: boolean;
		/** Choices for what the pane shows: [value, label]. */
		sources: [string, string][];
		onpick: (source: string) => void;
		onactivate: () => void;
		onopen: (entry: FsEntry) => void;
		/** Files dropped on the pane: upload them to its folder. */
		ondropfiles: (files: File[]) => void;
		/** The pane shows this computer without a folder: what it offers instead. */
		browser?: import('svelte').Snippet;
	}
	let { pane, active, sources, onpick, onactivate, onopen, ondropfiles, browser }: Props = $props();

	let list: HTMLDivElement | undefined = $state();
	let dragging = $state(false);

	// The cursor row stays in view as the keys move it.
	$effect(() => {
		const at = pane.cursor;
		void pane.rows.length;
		void tick().then(() => list?.querySelector<HTMLElement>(`[data-row="${at}"]`)?.scrollIntoView({ block: 'nearest' }));
	});

	function when(mtime: number | null): string {
		return mtime ? new Date(mtime * 1000).toLocaleString() : '';
	}

	function submitPath(event: SubmitEvent) {
		event.preventDefault();
		const typed = pane.typed?.trim();
		if (typed) void pane.open(typed.startsWith('/') ? typed : `${pane.path}/${typed}`);
		(event.currentTarget as HTMLFormElement).querySelector('input')?.blur();
		onactivate();
	}

	function drop(event: DragEvent) {
		event.preventDefault();
		dragging = false;
		const files = Array.from(event.dataTransfer?.files ?? []);
		if (files.length) ondropfiles(files);
	}

	const marked = $derived(pane.entries.filter((e) => pane.marks.has(e.name)));
	const markedSize = $derived(marked.reduce((n, e) => n + (e.dir ? 0 : e.size), 0));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="pane"
	class:active
	class:dragging
	onpointerdown={onactivate}
	ondragover={(e) => {
		if (!e.dataTransfer?.types.includes('Files')) return;
		e.preventDefault();
		dragging = true;
	}}
	ondragleave={() => (dragging = false)}
	ondrop={drop}
>
	<div class="head">
		<select value={pane.source} onchange={(e) => onpick((e.currentTarget as HTMLSelectElement).value)} aria-label={t('web.files_source')}>
			{#each sources as [value, label] (value)}<option {value}>{label}</option>{/each}
		</select>
		{#if pane.fs}
			<form class="path" onsubmit={submitPath}>
				<button type="button" onclick={() => pane.up()} disabled={pane.busy || pane.path === '/'} title={t('files.up')} aria-label={t('files.up')}>↑</button>
				<input
					value={pane.typed ?? pane.path}
					oninput={(e) => (pane.typed = (e.currentTarget as HTMLInputElement).value)}
					onkeydown={(e) => {
						e.stopPropagation();
						if (e.key === 'Escape') {
							pane.typed = null;
							(e.currentTarget as HTMLInputElement).blur();
							onactivate();
						}
					}}
					aria-label={t('files.path')}
					spellcheck="false"
					autocomplete="off"
				/>
				<button type="button" onclick={() => pane.refresh()} disabled={pane.busy} title={t('explorer.refresh')} aria-label={t('explorer.refresh')}>⟳</button>
			</form>
		{/if}
	</div>
	{#if pane.error}<p class="error">{t('web.files_error', { reason: pane.error })}</p>{/if}
	{#if !pane.fs}
		<div class="browser">{@render browser?.()}</div>
	{:else}
		<div class="list" bind:this={list} role="listbox" aria-multiselectable="true" aria-label={pane.label} tabindex="-1">
			{#each pane.rows as entry, i (entry.name)}
				{@const isMarked = pane.marks.has(entry.name)}
				<div
					class="row"
					class:cursor={i === pane.cursor}
					class:marked={isMarked}
					data-row={i}
					role="option"
					aria-selected={isMarked || i === pane.cursor}
					tabindex="-1"
					onclick={(e) => {
						pane.cursor = i;
						if (e.ctrlKey || e.metaKey) pane.toggleMark(entry);
					}}
					ondblclick={() => onopen(entry)}
					onkeydown={() => undefined}
				>
					<span class="name">
						<span class="icon" aria-hidden="true">{entry.name === UP ? '↰' : entry.dir ? '📁' : entry.link ? '🔗' : '📄'}</span>
						{entry.name}{entry.link && entry.dir ? '/' : ''}
					</span>
					<span class="num">{entry.dir ? '' : size(entry.size)}</span>
					<span class="time">{entry.name === UP ? '' : when(entry.mtime)}</span>
				</div>
			{/each}
			{#if pane.entries.length === 0 && !pane.busy && !pane.error}
				<p class="muted empty">{t('web.files_empty')}</p>
			{/if}
		</div>
		<p class="foot muted">
			{#if marked.length}
				{t('files.marked', { count: marked.length, size: size(markedSize) })}
			{:else if pane.current && pane.current.name !== UP}
				{pane.current.name}{pane.current.dir ? '' : ` · ${size(pane.current.size)}`}
			{:else}
				&nbsp;
			{/if}
		</p>
	{/if}
</div>

<style>
	.pane {
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
		flex: 1;
		border: 1px solid var(--border);
		border-radius: 8px;
		background: var(--bg-2);
		overflow: hidden;
	}
	.pane.active {
		border-color: var(--accent);
	}
	.pane.dragging {
		border-style: dashed;
		border-color: var(--accent);
	}
	.head {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 6px;
		border-bottom: 1px solid var(--border);
	}
	.head select {
		max-width: 100%;
	}
	.path {
		display: flex;
		gap: 4px;
	}
	.path input {
		flex: 1;
		min-width: 0;
		font-family: ui-monospace, monospace;
		font-size: 12px;
	}
	.path button {
		padding: 2px 8px;
	}
	.list {
		flex: 1;
		overflow: auto;
		min-height: 0;
		outline: none;
		font-size: 13px;
	}
	.row {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto auto;
		gap: 10px;
		padding: 2px 8px;
		cursor: default;
		white-space: nowrap;
		user-select: none;
	}
	.row.marked {
		color: var(--color-warning);
		font-weight: 600;
	}
	.row.cursor {
		background: var(--bg-3);
	}
	.pane.active .row.cursor {
		background: color-mix(in srgb, var(--accent) 28%, transparent);
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.icon {
		display: inline-block;
		width: 1.4em;
	}
	.num {
		text-align: right;
		color: var(--text-2);
		min-width: 6ch;
	}
	.time {
		color: var(--text-2);
		font-size: 12px;
	}
	.foot {
		margin: 0;
		padding: 3px 8px;
		border-top: 1px solid var(--border);
		font-size: 12px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.browser {
		flex: 1;
		overflow: auto;
		padding: 12px;
	}
	.empty {
		padding: 8px;
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
		margin: 0;
		padding: 4px 8px;
		font-size: 12px;
	}
	@media (max-width: 700px) {
		.time {
			display: none;
		}
	}
</style>
