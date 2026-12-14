<!--
	The person's snippets (saved commands, from the app's Snippets, synced in
	their own vault): search, then paste one into the terminal or run it.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import type { Snippet } from './lib/vault';

	interface Props {
		snippets: Snippet[];
		/** `run`: with Enter after it. */
		onpick: (command: string, run: boolean) => void;
		onclose: () => void;
	}
	let { snippets, onpick, onclose }: Props = $props();

	let query = $state('');
	const shown = $derived.by(() => {
		const q = query.trim().toLowerCase();
		if (!q) return snippets;
		return snippets.filter((s) =>
			[s.name, s.command, s.description ?? '', ...s.tags].some((x) => x.toLowerCase().includes(q))
		);
	});

	function onkey(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			e.preventDefault();
			onclose();
		} else if (e.key === 'Enter' && shown.length) {
			e.preventDefault();
			onpick(shown[0].command, false);
		}
	}
</script>

<div class="snippets" role="dialog" aria-label={t('web.term_snippets')}>
	<!-- svelte-ignore a11y_autofocus -->
	<input placeholder={t('snippets.search')} aria-label={t('snippets.search')} bind:value={query} onkeydown={onkey} autofocus={!matchMedia('(pointer: coarse)').matches} />
	{#if snippets.length === 0}
		<p class="muted">{t('snippets.empty')}</p>
	{:else if shown.length === 0}
		<p class="muted">{t('snippets.no_matches')}</p>
	{/if}
	<ul>
		{#each shown as s (s.id)}
			<li>
				<div class="text">
					<strong>{s.name}</strong>
					<code>{s.command}</code>
					{#if s.description}<span class="muted">{s.description}</span>{/if}
				</div>
				<div class="actions">
					<button type="button" onclick={() => onpick(s.command, false)}>{t('snippets.paste')}</button>
					<button type="button" class="primary" onclick={() => onpick(s.command, true)}>{t('snippets.run')}</button>
				</div>
			</li>
		{/each}
	</ul>
</div>

<style>
	.snippets {
		position: absolute;
		right: 0;
		top: calc(100% + 4px);
		z-index: 20;
		width: min(420px, calc(100vw - 24px));
		max-height: min(420px, 60vh);
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 8px;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
	}
	input {
		width: 100%;
		box-sizing: border-box;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	li {
		display: flex;
		gap: 8px;
		align-items: center;
		padding: 6px;
		border-radius: 6px;
		border: 1px solid var(--border);
	}
	.text {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		font-size: 12.5px;
	}
	code {
		font-family: ui-monospace, monospace;
		font-size: 12px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.actions {
		display: flex;
		gap: 4px;
		flex: none;
	}
	.actions button {
		padding: 3px 8px;
		font-size: 12px;
	}
	.muted {
		color: var(--text-2);
		margin: 0;
		font-size: 12px;
	}
</style>
