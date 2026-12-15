<script lang="ts">
	// Short notes from the app's pages (desk/toasts.svelte.ts).
	import { removeToast, toasts } from './desk/toasts.svelte';
</script>

{#if toasts.length}
	<div class="toasts" role="status" aria-live="polite">
		{#each toasts as toast (toast.id)}
			<button class="toast {toast.type}" onclick={() => removeToast(toast.id)}>{toast.message}</button>
		{/each}
	</div>
{/if}

<style>
	.toasts {
		position: fixed;
		bottom: 16px;
		left: 50%;
		transform: translateX(-50%);
		display: flex;
		flex-direction: column;
		gap: 8px;
		z-index: 300;
		max-width: min(560px, calc(100vw - 32px));
	}
	.toast {
		background: var(--bg-3);
		color: var(--text);
		border: 1px solid var(--border);
		border-left: 4px solid var(--accent);
		border-radius: 8px;
		padding: 10px 14px;
		text-align: left;
		box-shadow: 0 6px 20px rgb(0 0 0 / 0.3);
	}
	.toast.error {
		border-left-color: var(--danger);
	}
	.toast.success {
		border-left-color: var(--success);
	}
	.toast.warning {
		border-left-color: var(--color-warning);
	}
</style>
