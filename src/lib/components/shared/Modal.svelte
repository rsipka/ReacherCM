<script lang="ts">
	import { tick, type Snippet } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';

	interface Props {
		open: boolean;
		onclose: () => void;
		title?: string;
		maxWidth?: string;
		/** A fixed height, for a dialog whose size must not follow its content —
		 *  Settings, where switching tabs would otherwise resize the window. */
		height?: string;
		/** False for a body that lays itself out edge to edge and scrolls its own
		 *  regions, instead of the default 20px padding and a single scroll. */
		padded?: boolean;
		/** Stacking order of the backdrop. Default 100; raise for dialogs that
		 *  must sit above other modals (e.g. host-key verification over Connect). */
		zIndex?: number;
		/** Fill the whole screen on a phone, as a page of its own rather
		 *  than a box over the app. */
		fullOnPhone?: boolean;
		/** Never give the keyboard to a danger button on opening (a changed
		 *  host key or certificate), so a stray Enter cannot accept it. */
		guarded?: boolean;
		children: Snippet;
		actions?: Snippet;
	}

	let {
		open,
		onclose,
		title = '',
		maxWidth,
		height,
		padded = true,
		zIndex = 100,
		fullOnPhone = false,
		guarded = false,
		children,
		actions
	}: Props = $props();

	$effect(() => {
		if (!open) return;

		function onKeydown(e: KeyboardEvent) {
			if (e.key === 'Escape') {
				onclose();
			}
		}

		document.addEventListener('keydown', onKeydown);

		return () => {
			document.removeEventListener('keydown', onKeydown);
		};
	});

	let modalEl = $state<HTMLDivElement | undefined>();

	/*
	 * The dialog takes the keyboard when it opens. Before, whatever had it
	 * kept it: a terminal took Enter to the shell while the dialog stayed
	 * open. A dialog that focused something of its own (autofocus) keeps
	 * that. One with text fields only takes focus itself, so a phone does
	 * not pop its keyboard up. Otherwise its main button gets it and Enter
	 * presses it: the primary one, else a danger one (unless guarded),
	 * else the dialog itself. On closing, the keyboard goes back where it
	 * was.
	 */
	$effect(() => {
		if (!open) return;
		const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
		let cancelled = false;
		void tick().then(() =>
			requestAnimationFrame(() => {
				const el = modalEl;
				if (cancelled || !el || el.contains(document.activeElement)) return;
				before?.blur();
				(defaultFocus(el) ?? el).focus({ preventScroll: true });
			})
		);
		return () => {
			cancelled = true;
			const now = document.activeElement;
			if (before?.isConnected && (!now || now === document.body || !now.isConnected)) {
				before.focus({ preventScroll: true });
			}
		};
	});

	function defaultFocus(el: HTMLElement): HTMLElement | null {
		const text = el.querySelector(
			'textarea, select, [contenteditable="true"], input:not([type="checkbox"]):not([type="radio"]):not([type="button"]):not([type="submit"]):not([type="hidden"])'
		);
		if (text) return null;
		const footer = el.querySelector('.modal-actions');
		if (!footer) return null;
		const pick = (sel: string) => Array.from(footer.querySelectorAll<HTMLButtonElement>(sel)).filter((b) => !b.disabled).at(-1) ?? null;
		return pick('.btn-primary') ?? (guarded ? null : pick('.btn-danger'));
	}

	/*
	 * 🔴 NO CLICK-OUTSIDE DISMISSAL, DELIBERATELY. It used to live here as
	 * `if (e.target === e.currentTarget) onclose()` on the backdrop, and it
	 * threw away people's work: a `click` fires on the nearest common ancestor
	 * of where the button went DOWN and where it came UP, so pressing inside a
	 * field, dragging a few pixels past the edge and releasing makes the
	 * backdrop that ancestor. The dialog closed and whatever had been typed was
	 * gone. Selecting text in an input near the edge is enough to do it.
	 *
	 * A dialog closes by its own buttons, or by Escape, which is a deliberate
	 * keystroke nobody presses by accident. Do not add a backdrop handler back.
	 */
</script>

{#if open}
	<div class="backdrop glass" style:z-index={zIndex}>
		<div bind:this={modalEl} tabindex="-1" class="modal" class:full-on-phone={fullOnPhone} role="dialog" aria-modal="true" aria-label={title || t('common.close_dialog')} style:max-width={maxWidth} style:height={height}>
			{#if title}
				<header class="modal-header">
					<h2 class="modal-title">{title}</h2>
					<button class="modal-close" onclick={onclose} aria-label={t('common.close_dialog')}>
						<svg width="14" height="14" viewBox="0 0 14 14" fill="none">
							<path d="M1 1L13 13M13 1L1 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
						</svg>
					</button>
				</header>
			{/if}

			<div class="modal-body" class:flush={!padded}>
				{@render children()}
			</div>

			{#if actions}
				<footer class="modal-actions">
					{@render actions()}
				</footer>
			{/if}
		</div>
	</div>
{/if}

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		/* Clear of the phone's status and navigation bars (0 on a desktop). */
		padding: var(--safe-top) var(--safe-right) var(--safe-bottom) var(--safe-left);
		z-index: 100;
		display: flex;
		align-items: center;
		justify-content: center;
		animation: fadeIn var(--duration-default) var(--ease-default);
	}

	.modal:focus {
		outline: none;
	}

	.modal {
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border);
		border-radius: var(--radius-modal);
		box-shadow: var(--shadow-elevated);
		/* Never wider than the window: a phone with a large display size is
		   narrower than 320px. */
		min-width: min(320px, calc(100vw - 16px));
		max-width: 520px;
		width: 90%;
		max-height: 85vh;
		display: flex;
		flex-direction: column;
		overflow: hidden;
		animation: scaleIn var(--duration-default) var(--ease-default);
	}

	.modal-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 16px 20px;
		border-bottom: 1px solid var(--color-border);
	}

	.modal-title {
		font-size: 1rem;
		font-weight: 600;
		color: var(--color-text-primary);
		margin: 0;
	}

	.modal-close {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		border: none;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.modal-close:hover {
		background-color: var(--color-surface-active);
		color: var(--color-text-primary);
	}

	.modal-body {
		padding: 20px;
		overflow-y: auto;
		flex: 1;
		min-height: 0;
	}

	.modal-body.flush {
		padding: 0;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}

	.modal-actions {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		padding: 16px 20px;
		border-top: 1px solid var(--color-border);
	}

	@keyframes fadeIn {
		from {
			opacity: 0;
		}
		to {
			opacity: 1;
		}
	}

	@keyframes scaleIn {
		from {
			opacity: 0;
			transform: scale(0.95);
		}
		to {
			opacity: 1;
			transform: scale(1);
		}
	}

	@media (max-width: 640px), (max-height: 480px) {
		.backdrop:has(.full-on-phone) {
			padding: 0;
		}

		/* !important: the caller's max-width and height arrive as inline styles. */
		.modal.full-on-phone {
			width: 100%;
			max-width: none !important;
			height: 100% !important;
			max-height: none;
			min-width: 0;
			border: none;
			border-radius: 0;
			padding: var(--safe-top) var(--safe-right) var(--safe-bottom) var(--safe-left);
			animation: none;
		}
	}

	@media (prefers-reduced-motion: reduce) {
		.backdrop,
		.modal {
			animation: none;
		}
	}
</style>
