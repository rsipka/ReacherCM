<!--
	The row of extra keys above a phone's keyboard (Esc, Tab, Ctrl, Alt,
	arrows, symbols...), in the order picked in the app (Settings > Terminal
	> Phone keys, synced). Ctrl and Alt stay held for the next key, typed or
	tapped. Tapping keeps the keyboard up: the terminal keeps the focus.
-->
<script lang="ts">
	import { barKeyLabel, barKeys } from '#lib/terminal/bar-keys.js';
	import { keySequence, type Held } from './lib/keybar';
	import { prefs } from './lib/prefs.svelte';

	interface Props {
		held: Held;
		/** Whether the program asked for application cursor keys. */
		appCursor: () => boolean;
		send: (data: string) => void;
	}
	let { held = $bindable(), appCursor, send }: Props = $props();

	const keys = $derived(barKeys(prefs.barKeys));

	function press(e: PointerEvent, id: string) {
		// Not a focus change: the keyboard stays up.
		e.preventDefault();
		if (id === 'ctrl' || id === 'alt') {
			held = { ...held, [id]: !held[id] };
			return;
		}
		const seq = keySequence(id, held, appCursor());
		held = { ctrl: false, alt: false };
		if (seq) send(seq);
	}
</script>

<div class="keybar" role="toolbar">
	{#each keys as id (id)}
		<button
			type="button"
			class:on={(id === 'ctrl' && held.ctrl) || (id === 'alt' && held.alt)}
			aria-pressed={id === 'ctrl' ? held.ctrl : id === 'alt' ? held.alt : undefined}
			onpointerdown={(e) => press(e, id)}
			onclick={(e) => e.preventDefault()}>{barKeyLabel(id)}</button
		>
	{/each}
</div>

<style>
	.keybar {
		display: flex;
		gap: 4px;
		overflow-x: auto;
		scrollbar-width: none;
		padding: 2px 0;
		flex: none;
	}
	.keybar::-webkit-scrollbar {
		display: none;
	}
	button {
		flex: none;
		min-width: 40px;
		height: 34px;
		padding: 0 8px;
		font-family: ui-monospace, monospace;
		font-size: 13px;
		touch-action: manipulation;
	}
	button.on {
		background: var(--accent, #4c8bf5);
		color: #fff;
		border-color: var(--accent, #4c8bf5);
	}
</style>
