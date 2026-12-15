<!--
	Compare: the chosen sessions' settings side by side, one column per
	session, with the app's rules (#lib/sessions/compare). Rows where they
	differ are marked; passwords and other secrets stay masked until their
	row's eye (or Show passwords) reveals them.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { compareSessions, type CompareNames } from '#lib/sessions/compare.js';
	import type { SessionConfig } from '#lib/ipc/sessions.js';
	import { vaultLabel, type Picked } from './lib/tree';
	import type { VaultView } from './lib/vault';

	interface Props {
		picked: Picked[];
		vaults: VaultView[];
		/** Opens one session's editor. */
		onedit?: (p: Picked) => void;
		onclose: () => void;
	}
	let { picked, vaults, onedit, onclose }: Props = $props();

	let onlyDiff = $state(false);
	let showAll = $state(false);
	let revealed = $state(new Set<string>());

	function folderPath(vault: VaultView, id: string): string | undefined {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		if (!byId.has(id)) return undefined;
		const names: string[] = [];
		const seen = new Set<string>();
		for (let c = byId.get(id); c && !seen.has(c.id); c = c.parent_id ? byId.get(c.parent_id) : undefined) {
			seen.add(c.id);
			names.unshift(c.name);
		}
		return names.join(' / ');
	}

	const names: CompareNames = {
		folder: (id) => {
			for (const p of picked) {
				const path = folderPath(p.vault, id);
				if (path) return path;
			}
			return undefined;
		},
		vault: (id) => {
			const v = vaults.find((x) => x.id === id);
			return v ? vaultLabel(v) : undefined;
		},
		credential: (id) => {
			for (const v of vaults) {
				const c = v.credentials.get(id);
				if (c) return String(c.name ?? '') || undefined;
			}
			return undefined;
		},
		session: (id) => {
			for (const v of vaults) {
				const s = v.sessions.find((x) => x.id === id);
				if (s) return s.name;
			}
			return undefined;
		},
		key: (id) => vaults.find((v) => v.personal)?.sshKeys?.find((k) => k.id === id)?.name
	};

	/** The i18n text for a key, or undefined when there is none. */
	function tr(key: string): string | undefined {
		const text = t(key);
		return text && text !== key ? text : undefined;
	}

	// A plain copy of each saved session: what the app compares.
	const sessions = $derived(picked.map((p) => JSON.parse(JSON.stringify(p.session.raw)) as SessionConfig));
	const rows = $derived(compareSessions(sessions, tr, names));
	const diffCount = $derived(rows.filter((r) => r.differs).length);
	const shownRows = $derived(onlyDiff ? rows.filter((r) => r.differs) : rows);

	function toggleRow(key: string) {
		const next = new Set(revealed);
		if (next.has(key)) next.delete(key);
		else next.add(key);
		revealed = next;
	}
</script>

<div class="editor card compare">
	<h2>{t('compare.title', { count: String(picked.length) })}</h2>
	<div class="toolbar">
		<span class="summary">{diffCount === 0 ? t('compare.all_same') : t('compare.diff_n', { count: String(diffCount) })}</span>
		<label class="check"><input type="checkbox" bind:checked={onlyDiff} /> {t('compare.only_diff')}</label>
		{#if rows.some((r) => r.secret)}
			<label class="check"><input type="checkbox" bind:checked={showAll} /> {t('compare.show_secrets')}</label>
		{/if}
	</div>
	<div class="scroll">
		<table>
			<thead>
				<tr>
					<th class="label-col" scope="col">{t('compare.setting')}</th>
					{#each picked as p (p.vault.id + p.session.id)}
						<th scope="col">
							{#if onedit && !p.vault.readOnly}
								<button class="name" type="button" title={t('compare.edit_one', { name: p.session.name })} onclick={() => onedit?.(p)}>{p.session.name}</button>
							{:else}
								{p.session.name}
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
							{row.label}
							{#if row.secret && !showAll && row.cells.some((c) => c.text !== null)}
								<button class="eye" type="button" aria-pressed={shown} title={t(shown ? 'common.hide_password' : 'common.show_password')} aria-label={t(shown ? 'common.hide_password' : 'common.show_password')} onclick={() => toggleRow(row.key)}>
									<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" /><circle cx="12" cy="12" r="3" />{#if shown}<path d="M3 3l18 18" />{/if}</svg>
								</button>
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
					<tr><td class="empty" colspan={picked.length + 1}>{t('compare.all_same')}</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
	<div class="row">
		<button onclick={onclose}>{t('web.close')}</button>
	</div>
</div>

<style>
	h2 {
		margin: 0;
	}
	.toolbar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px 16px;
		font-size: 13px;
	}
	.summary {
		color: var(--text-2);
		margin-right: auto;
	}
	.check {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		cursor: pointer;
		white-space: nowrap;
	}
	.check input {
		width: auto;
	}
	.scroll {
		overflow: auto;
		max-height: min(65vh, 640px);
		border: 1px solid var(--border);
		border-radius: 6px;
	}
	table {
		border-collapse: separate;
		border-spacing: 0;
		font-size: 13px;
		min-width: 100%;
	}
	th,
	td {
		padding: 5px 10px;
		text-align: left;
		vertical-align: top;
		border-bottom: 1px solid var(--border);
	}
	thead th {
		position: sticky;
		top: 0;
		z-index: 2;
		background: var(--bg-2);
		white-space: nowrap;
	}
	.label-col {
		position: sticky;
		left: 0;
		z-index: 1;
		background: var(--bg-2);
		color: var(--text-2);
		font-weight: 500;
		min-width: 140px;
		max-width: 220px;
		border-right: 1px solid var(--border);
	}
	thead .label-col {
		z-index: 3;
	}
	td {
		min-width: 130px;
		max-width: 320px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	td.unset {
		color: var(--text-2);
	}
	tr.differs > th.label-col {
		box-shadow: inset 3px 0 0 var(--color-warning, #b7791f);
		color: var(--text);
	}
	tr.differs > td {
		background: color-mix(in srgb, var(--accent) 8%, transparent);
	}
	td.other {
		font-weight: 600;
		color: var(--accent);
	}
	.masked {
		letter-spacing: 0.1em;
		color: var(--text-2);
	}
	.name,
	.eye {
		background: none;
		border: none;
		padding: 0;
		font: inherit;
		color: var(--accent);
		cursor: pointer;
		width: auto;
	}
	.eye {
		margin-left: 4px;
		color: var(--text-2);
		vertical-align: middle;
	}
	.name:hover {
		text-decoration: underline;
	}
	.empty {
		color: var(--text-2);
		text-align: center;
		padding: 16px;
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
