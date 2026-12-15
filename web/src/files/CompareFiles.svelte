<script lang="ts">
	// Two text files side by side, their differences marked (the app's
	// Compare files, #lib/explorer/compare).
	import { t } from '../../../src/lib/i18n';
	import { countChanges, diffLines } from '#lib/explorer/compare.js';
	import FileModal from './FileModal.svelte';

	interface Props {
		left: { label: string; text: string };
		right: { label: string; text: string };
		onclose: () => void;
	}
	let { left, right, onclose }: Props = $props();

	let all = $state(false);
	let wrap = $state(false);
	const rows = $derived(all ? diffLines(left.text, right.text, null) : diffLines(left.text, right.text));
	const changes = $derived(countChanges(rows));
</script>

<FileModal title={t('files.compare_files')} wide {onclose}>
	{#snippet tools()}
		<span class="small" class:muted={changes === 0}>{changes === 0 ? t('files.identical') : t('files.changed_lines', { count: changes })}</span>
		<label class="small"><input type="checkbox" bind:checked={all} /> {t('files.all_lines')}</label>
		<label class="small"><input type="checkbox" bind:checked={wrap} /> {t('files.wrap')}</label>
	{/snippet}
	<div class="grid" class:wrap>
		<div class="title" title={left.label}>{left.label}</div>
		<div class="title" title={right.label}>{right.label}</div>
		{#each rows as row, i (i)}
			{#if row.kind === 'gap'}
				<div class="gap">{t('files.unchanged_lines', { count: row.leftNo ?? 0 })}</div>
			{:else}
				<div class="cell {row.kind}" class:empty={row.leftNo === undefined}><span class="no">{row.leftNo ?? ''}</span>{row.left ?? ''}</div>
				<div class="cell {row.kind}" class:empty={row.rightNo === undefined}><span class="no">{row.rightNo ?? ''}</span>{row.right ?? ''}</div>
			{/if}
		{/each}
	</div>
</FileModal>

<style>
	.grid {
		display: grid;
		grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
		font-family: ui-monospace, monospace;
		font-size: 12px;
		line-height: 1.45;
	}
	.title {
		position: sticky;
		top: -12px;
		background: var(--bg-2);
		padding: 4px 6px;
		font-family: system-ui, sans-serif;
		font-weight: 600;
		border-bottom: 1px solid var(--border);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.cell {
		white-space: pre;
		overflow: hidden;
		padding: 0 6px;
		min-height: 1.45em;
	}
	.wrap .cell {
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.no {
		display: inline-block;
		width: 5ch;
		color: var(--text-2);
		user-select: none;
	}
	.changed {
		background: color-mix(in srgb, var(--color-warning) 18%, transparent);
	}
	.removed {
		background: color-mix(in srgb, var(--danger) 18%, transparent);
	}
	.added {
		background: color-mix(in srgb, var(--success) 18%, transparent);
	}
	.empty {
		background: var(--bg-3);
	}
	.gap {
		grid-column: 1 / -1;
		text-align: center;
		color: var(--text-2);
		background: var(--bg-3);
		font-family: system-ui, sans-serif;
	}
	.small {
		font-size: 12px;
	}
	.muted {
		color: var(--text-2);
	}
	label {
		display: flex;
		gap: 4px;
		align-items: center;
	}
</style>
