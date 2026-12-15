<!--
	Above the terminals while any is chosen for broadcast, as in the app:
	what typing in the tab in front does, and the way out. Typing into the
	wrong servers is the danger, so this never hides while a broadcast is on.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { BROADCAST_ICON } from '#lib/terminal/broadcast.js';
	import { broadcastTargets, broadcastToAll, canBroadcast, stopBroadcast, terminalCount, toggleBroadcast } from './lib/broadcast.svelte';

	interface Props {
		/** The tab in front (focused), if any. */
		active: string | null;
	}
	let { active }: Props = $props();

	const targets = $derived(broadcastTargets());
	const here = $derived(!!active && targets.includes(active));
	const canJoin = $derived(!here && !!active && canBroadcast(active));
	const on = $derived(targets.length >= 2);
	const message = $derived(
		!on ? t('web.broadcast_one') : here ? t('broadcast.bar_on', { count: String(targets.length) }) : t('broadcast.bar_elsewhere', { count: String(targets.length) })
	);
</script>

{#if targets.length > 0}
	<div class="broadcast-bar" class:live={on && here} role="status" aria-live="polite">
		<svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
			<path d={BROADCAST_ICON} stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
		</svg>
		<span class="text">{message}</span>
		{#if canJoin && active}
			{@const id = active}
			<button class="bar-btn" onclick={() => toggleBroadcast(id)}>{t('broadcast.include_this')}</button>
		{:else if here && active}
			{@const id = active}
			<button class="bar-btn" onclick={() => toggleBroadcast(id)}>{t('broadcast.leave_this')}</button>
		{/if}
		{#if targets.length < terminalCount()}
			<button class="bar-btn" onclick={broadcastToAll}>{t('broadcast.all')}</button>
		{/if}
		<button class="bar-btn" onclick={stopBroadcast}>{t('broadcast.stop')}</button>
	</div>
{/if}

<style>
	.broadcast-bar {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 4px 10px;
		min-height: 32px;
		margin-bottom: 8px;
		border-radius: 8px;
		font-size: 13px;
		color: var(--text);
		background: color-mix(in srgb, var(--color-warning) 14%, var(--bg));
		border: 1px solid color-mix(in srgb, var(--color-warning) 50%, transparent);
		flex-wrap: wrap;
	}
	/* Typing here goes to several servers: as loud as the bar gets. */
	.broadcast-bar.live {
		background: var(--color-warning);
		color: #1c1c1e;
		font-weight: 600;
	}
	svg {
		flex-shrink: 0;
	}
	.text {
		flex: 1;
		min-width: 0;
	}
	.bar-btn {
		flex-shrink: 0;
		padding: 2px 10px;
		border-radius: 6px;
		border: 1px solid currentColor;
		background: transparent;
		color: inherit;
		font: inherit;
		font-weight: 600;
	}
	.bar-btn:hover {
		background: color-mix(in srgb, currentColor 12%, transparent);
	}
</style>
