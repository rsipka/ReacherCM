<!--
	A folder's icon and its colour, picked as in the app's Icon… dialog: the
	plain folder, the app's symbols or the OS and vendor logos, with search.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import FolderIcon from '#lib/components/sessions/FolderIcon.svelte';
	import { folderColors, folderLogos, folderSymbols } from '#lib/data/folder-icons.js';
	import { matchesQuery } from '#lib/utils/search.js';

	interface Props {
		icon: string | null;
		color: string | null;
		/** The folder's name, for the search's label. */
		name?: string;
	}
	let { icon = $bindable(), color = $bindable(), name = '' }: Props = $props();

	let query = $state('');
	const logos = folderLogos();
	const symbols = $derived(folderSymbols.filter((s) => matchesQuery(query, [s.key, s.words])));
	const shownLogos = $derived(logos.filter((l) => matchesQuery(query, [l.title, l.value.slice(3)])));
</script>

<div class="picker" role="group" aria-label={t('folder.icon_title', { name })}>
	<input class="search" type="search" placeholder={t('folder.icon_search')} aria-label={t('folder.icon_search')} bind:value={query} />
	<div class="label">{t('folder.icon_color')}</div>
	<div class="colors" role="radiogroup" aria-label={t('folder.icon_color')}>
		<button type="button" class="swatch" class:current={!color} role="radio" aria-checked={!color} title={t('folder.icon_color_default')} aria-label={t('folder.icon_color_default')} onclick={() => (color = null)}>⁄</button>
		{#each folderColors as c (c.key)}
			<button type="button" class="swatch" class:current={color === c.key} role="radio" aria-checked={color === c.key} title={c.key} aria-label={c.key} style:background={c.hex} onclick={() => (color = c.key)}></button>
		{/each}
	</div>
	<div class="scroll">
		{#if !query.trim()}
			<div class="label">{t('folder.icon_default')}</div>
			<div class="grid">
				<button type="button" class="cell" class:current={!icon} title={t('folder.icon_default')} aria-label={t('folder.icon_default')} onclick={() => (icon = null)}>
					<FolderIcon icon={null} {color} size={16} />
				</button>
			</div>
		{/if}
		{#if symbols.length}
			<div class="label">{t('folder.icon_symbols')}</div>
			<div class="grid">
				{#each symbols as s (s.key)}
					{@const value = `fa:${s.key}`}
					<button type="button" class="cell" class:current={icon === value} title={s.key} aria-label={s.key} onclick={() => (icon = value)}>
						<FolderIcon icon={value} {color} size={16} />
					</button>
				{/each}
			</div>
		{/if}
		{#if shownLogos.length}
			<div class="label">{t('folder.icon_logos')}</div>
			<div class="grid">
				{#each shownLogos as l (l.value)}
					<button type="button" class="cell" class:current={icon === l.value} title={l.title} aria-label={l.title} onclick={() => (icon = l.value)}>
						<FolderIcon icon={l.value} {color} size={16} />
					</button>
				{/each}
			</div>
		{/if}
		{#if !symbols.length && !shownLogos.length}
			<p class="empty">{t('folder.icon_none_found')}</p>
		{/if}
	</div>
</div>

<style>
	.picker {
		display: flex;
		flex-direction: column;
		gap: 6px;
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 8px;
	}
	.search {
		width: 100%;
		box-sizing: border-box;
	}
	.label {
		font-size: 11px;
		color: var(--text-2);
		margin-top: 2px;
	}
	.colors {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.swatch {
		width: 20px;
		height: 20px;
		padding: 0;
		border-radius: 50%;
		border: 1px solid var(--border);
		background: transparent;
		color: var(--text-2);
		font-size: 11px;
		display: grid;
		place-items: center;
	}
	.current {
		outline: 2px solid var(--accent, #4c8bf5);
		outline-offset: 1px;
	}
	.scroll {
		max-height: 190px;
		overflow-y: auto;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(32px, 1fr));
		gap: 4px;
	}
	.cell {
		height: 32px;
		padding: 0;
		display: grid;
		place-items: center;
		background: none;
	}
	.empty {
		color: var(--text-2);
		font-size: 12px;
		margin: 4px 0;
	}
</style>
