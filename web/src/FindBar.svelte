<!--
	Find in a terminal's scrollback, as the app's terminal bar does: matches
	marked, Enter for the next one, Shift+Enter for the one before, Escape
	closes and gives the keyboard back to the terminal.
-->
<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import type { SearchAddon } from '@xterm/addon-search';
	import { t } from '../../src/lib/i18n';

	interface Props {
		search: SearchAddon;
		/** What to look for first (the selection). */
		initial?: string;
		onclose: () => void;
	}
	let { search, initial = '', onclose }: Props = $props();

	let query = $state(untrack(() => initial));
	let caseSensitive = $state(false);
	let result = $state<{ index: number; count: number }>({ index: -1, count: 0 });
	let input = $state<HTMLInputElement | undefined>();

	const decorations = {
		matchBackground: '#e8b73066',
		activeMatchBackground: '#ff9f0a',
		matchOverviewRuler: '#e8b730',
		activeMatchColorOverviewRuler: '#ff9f0a'
	};

	onMount(() => {
		const sub = search.onDidChangeResults((e) => (result = { index: e.resultIndex, count: e.resultCount }));
		input?.focus();
		input?.select();
		return () => {
			sub.dispose();
			search.clearDecorations();
		};
	});

	/** Focus the field again (Ctrl+Shift+F while open). */
	export function focus(text?: string) {
		if (text) query = text;
		input?.focus();
		input?.select();
	}

	$effect(() => {
		const q = query;
		const cs = caseSensitive;
		if (q) search.findNext(q, { caseSensitive: cs, decorations, incremental: true });
		else {
			search.clearDecorations();
			result = { index: -1, count: 0 };
		}
	});

	function next(back = false) {
		if (!query) return;
		if (back) search.findPrevious(query, { caseSensitive, decorations });
		else search.findNext(query, { caseSensitive, decorations });
	}

	const count = $derived(!query ? '' : result.count ? `${result.index + 1}/${result.count}` : t('logviewer.no_matches'));
</script>

<div class="find" role="search">
	<input
		bind:this={input}
		type="search"
		spellcheck="false"
		autocapitalize="off"
		placeholder={t('termbar.find_placeholder')}
		aria-label={t('termbar.find')}
		bind:value={query}
		onkeydown={(e) => {
			if (e.key === 'Enter') {
				e.preventDefault();
				next(e.shiftKey);
			} else if (e.key === 'Escape') {
				e.preventDefault();
				onclose();
			}
		}}
	/>
	<span class="count" aria-live="polite">{count}</span>
	<button type="button" class="icon" title={t('logviewer.prev')} aria-label={t('logviewer.prev')} onclick={() => next(true)}>
		<svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10l4-4 4 4" /></svg>
	</button>
	<button type="button" class="icon" title={t('logviewer.next')} aria-label={t('logviewer.next')} onclick={() => next()}>
		<svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6l4 4 4-4" /></svg>
	</button>
	<button type="button" class="icon" class:on={caseSensitive} title={t('logviewer.case')} aria-label={t('logviewer.case')} aria-pressed={caseSensitive} onclick={() => (caseSensitive = !caseSensitive)}>Aa</button>
	<button type="button" class="icon" title={t('web.close')} aria-label={t('web.close')} onclick={onclose}>×</button>
</div>

<style>
	.find {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	input {
		width: 200px;
		font-size: 13px;
		padding: 4px 8px;
	}
	.count {
		font-size: 11px;
		color: var(--text-2);
		min-width: 3em;
		white-space: nowrap;
	}
	.icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		min-width: 28px;
		height: 28px;
		padding: 0 6px;
		font-size: 12px;
	}
	.icon.on {
		background: var(--accent);
		border-color: var(--accent);
		color: #fff;
	}
	@media (max-width: 640px) {
		input {
			width: 120px;
			flex: 1;
		}
		.find {
			width: 100%;
		}
	}
</style>
