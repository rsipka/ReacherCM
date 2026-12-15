<script lang="ts">
	// A dialog over the file manager. Keys typed in it stay in it (the file
	// manager's own keys do not act behind it); Escape closes it.
	import { tick, type Snippet } from 'svelte';

	interface Props {
		title: string;
		/** Large (viewer, editor, compare) rather than a small question. */
		wide?: boolean;
		onclose: () => void;
		/** Buttons in the title row. */
		tools?: Snippet;
		children: Snippet;
	}
	let { title, wide = false, onclose, tools, children }: Props = $props();

	/** The keys come to the dialog, unless a field in it already took them. */
	function takeFocus(node: HTMLElement) {
		void tick().then(() => {
			if (!node.contains(document.activeElement)) node.focus();
		});
	}
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div
	class="backdrop"
	onclick={(e) => e.target === e.currentTarget && onclose()}
	onkeydown={(e) => {
		e.stopPropagation();
		if (e.key === 'Escape') {
			e.preventDefault();
			onclose();
		}
	}}
>
	<div class="modal" class:wide role="dialog" aria-modal="true" aria-label={title} tabindex="-1" use:takeFocus>
		<div class="head">
			<strong>{title}</strong>
			<span class="spacer"></span>
			{@render tools?.()}
			<button class="close" onclick={onclose} aria-label="✕">✕</button>
		</div>
		<div class="body">{@render children()}</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 40;
		background: rgba(0, 0, 0, 0.45);
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 2vh 2vw;
	}
	.modal {
		width: min(560px, 96vw);
		max-height: 90vh;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}
	.modal:focus {
		outline: none;
	}
	.modal.wide {
		width: min(1400px, 96vw);
		height: 88vh;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 12px;
		border-bottom: 1px solid var(--border);
		overflow-wrap: anywhere;
	}
	.spacer {
		flex: 1;
	}
	.close {
		padding: 2px 8px;
	}
	.body {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 12px;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	@media (max-width: 700px) {
		.backdrop {
			padding: 0;
		}
		.modal:focus {
		outline: none;
	}
	.modal.wide {
			width: 100vw;
			height: 100dvh;
			border-radius: 0;
		}
	}
</style>
