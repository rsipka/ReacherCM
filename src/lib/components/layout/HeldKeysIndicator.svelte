<script lang="ts">
	/**
	 * Key caps for the modifier keys held right now (Ctrl, Shift, Alt, AltGr,
	 * Win/Cmd), in the window's bottom row: the status bar's, or the session
	 * monitor bar's. Nothing shows while no modifier is held. Settings >
	 * Appearance > "Show held modifier keys" turns it off.
	 */
	import { onMount } from 'svelte';
	import { getSettings } from '#lib/state/settings.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { heldKeys, installHeldKeys, type HeldKey } from '#lib/state/held-keys.svelte.js';
	import { isMac, isIos, isWindows } from '#lib/platform.js';

	onMount(installHeldKeys);

	const apple = isMac() || isIos();
	const LABELS: Record<HeldKey, string> = apple
		? { ctrl: '⌃ Control', shift: '⇧ Shift', alt: '⌥ Option', altgr: 'AltGr', meta: '⌘ Cmd' }
		: { ctrl: 'Ctrl', shift: 'Shift', alt: 'Alt', altgr: 'AltGr', meta: isWindows() ? 'Win' : 'Super' };

	let settings = $derived(getSettings());
	let keys = $derived(settings.heldKeys ? heldKeys() : []);
</script>

{#if keys.length}
	<span class="held-keys" title={t('heldkeys.hint')} aria-live="polite">
		{#each keys as key (key)}
			<kbd class="cap">{LABELS[key]}</kbd>
		{/each}
	</span>
{/if}

<style>
	.held-keys {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		flex-shrink: 0;
		white-space: nowrap;
	}

	.cap {
		font-family: inherit;
		font-size: 10px;
		line-height: 14px;
		padding: 0 5px;
		border: 1px solid var(--color-border);
		border-bottom-width: 2px;
		border-radius: 4px;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
	}
</style>
