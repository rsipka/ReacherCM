<!--
	Compare: the selected sessions' settings side by side, one column per
	session. Rows where the sessions differ are marked, and a cell that is
	not what the first session has gets the accent. Secrets stay masked
	until their row's eye (or Show passwords) reveals them.
-->
<script lang="ts">
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import RevealButton from '#lib/components/shared/RevealButton.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { compareSessions, type CompareNames } from '#lib/sessions/compare.js';
	import type { SessionConfig } from '#lib/ipc/sessions.js';

	interface Props {
		open: boolean;
		sessions: SessionConfig[];
		names?: CompareNames;
		onclose: () => void;
		/** Opens one session's editor. */
		onedit?: (session: SessionConfig) => void;
	}

	let { open, sessions, names = {}, onclose, onedit }: Props = $props();

	let onlyDiff = $state(false);
	let showAll = $state(false);
	let revealed = $state(new Set<string>());

	$effect(() => {
		if (!open) {
			showAll = false;
			revealed = new Set();
		}
	});

	/** The i18n text for a key, or undefined when there is none. */
	function tr(key: string): string | undefined {
		const text = t(key);
		return text && text !== key ? text : undefined;
	}

	let rows = $derived(open ? compareSessions(sessions, tr, names) : []);
	let diffCount = $derived(rows.filter((r) => r.differs).length);
	let shownRows = $derived(onlyDiff ? rows.filter((r) => r.differs) : rows);

	function toggleRow(key: string, shown: boolean): void {
		const next = new Set(revealed);
		if (shown) next.add(key);
		else next.delete(key);
		revealed = next;
	}
</script>

<Modal {open} {onclose} title={t('compare.title', { count: String(sessions.length) })} maxWidth="min(1100px, 96vw)" fullOnPhone>
	<div class="compare">
		<div class="toolbar">
			<span class="summary">
				{diffCount === 0 ? t('compare.all_same') : t('compare.diff_n', { count: String(diffCount) })}
			</span>
			<label class="check">
				<input type="checkbox" bind:checked={onlyDiff} />
				{t('compare.only_diff')}
			</label>
			{#if rows.some((r) => r.secret)}
				<label class="check">
					<input type="checkbox" bind:checked={showAll} />
					{t('compare.show_secrets')}
				</label>
			{/if}
		</div>

		<div class="scroll">
			<table>
				<thead>
					<tr>
						<th class="label-col" scope="col">{t('compare.setting')}</th>
						{#each sessions as s (s.id)}
							<th scope="col">
								{#if onedit}
									<button class="name" type="button" title={t('compare.edit_one', { name: s.name })} onclick={() => onedit?.(s)}>{s.name}</button>
								{:else}
									{s.name}
								{/if}
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each shownRows as row (row.key)}
						{@const shown = showAll || revealed.has(row.key)}
						<tr class:differs={row.differs}>
							<th class="label-col" scope="row">
								<span class="label-text">{row.label}</span>
								{#if row.secret && !showAll && row.cells.some((c) => c.text !== null)}
									<span class="reveal">
										<RevealButton bind:shown={() => revealed.has(row.key), (v) => toggleRow(row.key, v)} />
									</span>
								{/if}
							</th>
							{#each row.cells as cell, i (i)}
								<td class:other={row.differs && i > 0 && cell.text !== row.cells[0].text} class:unset={cell.text === null}>
									{#if cell.text === null}
										—
									{:else if row.secret && !shown}
										<span class="masked" aria-label={t('compare.hidden')}>••••••••</span>
									{:else}
										{cell.text}
									{/if}
								</td>
							{/each}
						</tr>
					{:else}
						<tr><td class="empty" colspan={sessions.length + 1}>{t('compare.all_same')}</td></tr>
					{/each}
				</tbody>
			</table>
		</div>
	</div>

	{#snippet actions()}
		<Button variant="secondary" onclick={onclose}>{t('common.close')}</Button>
	{/snippet}
</Modal>

<style>
	.compare {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-height: 0;
	}
	.toolbar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px 16px;
		font-size: 0.8125rem;
	}
	.summary {
		color: var(--color-text-secondary);
		margin-right: auto;
	}
	.check {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		cursor: pointer;
		color: var(--color-text-primary);
	}
	.scroll {
		overflow: auto;
		max-height: min(65vh, 640px);
		border: 1px solid var(--color-border);
		border-radius: 6px;
	}
	table {
		border-collapse: separate;
		border-spacing: 0;
		font-size: 0.8125rem;
		min-width: 100%;
	}
	th,
	td {
		padding: 5px 10px;
		text-align: left;
		vertical-align: top;
		border-bottom: 1px solid var(--color-border);
	}
	thead th {
		position: sticky;
		top: 0;
		z-index: 2;
		background: var(--color-bg-elevated);
		font-weight: 600;
		white-space: nowrap;
	}
	.label-col {
		position: sticky;
		left: 0;
		z-index: 1;
		background: var(--color-bg-elevated);
		color: var(--color-text-secondary);
		font-weight: 500;
		min-width: 160px;
		max-width: 240px;
		border-right: 1px solid var(--color-border);
	}
	thead .label-col {
		z-index: 3;
	}
	tbody th.label-col {
		display: table-cell;
	}
	.label-text {
		display: inline;
	}
	.reveal {
		position: relative;
		display: inline-block;
		width: 22px;
		height: 16px;
		vertical-align: middle;
		margin-left: 4px;
	}
	td {
		min-width: 140px;
		max-width: 320px;
		color: var(--color-text-primary);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	td.unset {
		color: var(--color-text-tertiary);
	}
	tr.differs > th.label-col {
		box-shadow: inset 3px 0 0 var(--color-warning);
		color: var(--color-text-primary);
	}
	tr.differs > td {
		background: var(--color-accent-subtle);
	}
	td.other {
		font-weight: 600;
		color: var(--color-accent);
	}
	.masked {
		letter-spacing: 0.1em;
		color: var(--color-text-secondary);
	}
	.name {
		background: none;
		border: none;
		padding: 0;
		font: inherit;
		color: var(--color-accent);
		cursor: pointer;
	}
	.name:hover {
		text-decoration: underline;
	}
	.empty {
		color: var(--color-text-secondary);
		text-align: center;
		padding: 16px;
	}
</style>
