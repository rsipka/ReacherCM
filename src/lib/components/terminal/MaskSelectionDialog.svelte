<script lang="ts">
	import { onDestroy, onMount, untrack } from 'svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import { historyCheckMaskPattern } from '#lib/ipc/history.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getSettings, sessionMaskPatterns, updateSetting } from '#lib/state/settings.svelte.js';
	import { literalMaskPattern, suggestMaskPattern, type MaskSelection } from '#lib/terminal/mask-pattern.js';

	let { selection, onclose }: { selection: MaskSelection; onclose: () => void } = $props();

	let pattern = $state(untrack(() => suggestMaskPattern(selection)));
	let input = $state<HTMLInputElement>();
	let error = $state('');
	let saving = $state(false);
	let closed = false;

	onMount(() => input?.focus());
	onDestroy(() => { closed = true; });

	function close(): void {
		closed = true;
		onclose();
	}

	function useExactText(): void {
		pattern = literalMaskPattern(selection.selected);
		error = '';
		input?.focus();
	}

	async function save(): Promise<void> {
		const rule = pattern.trim();
		if (!rule || saving) return;
		error = '';
		saving = true;
		try {
			const { before, selected, after } = selection;
			const matches = await historyCheckMaskPattern(rule, before, selected, after);
			if (closed) return;
			if (!matches) {
				error = t('history.mask_no_match');
				return;
			}
			if (!sessionMaskPatterns().includes(rule)) {
				const existing = getSettings().historyPatterns.trimEnd();
				updateSetting('historyPatterns', existing ? `${existing}\n${rule}` : rule);
			}
			close();
		} catch {
			if (!closed) error = t('history.mask_invalid');
		} finally {
			saving = false;
		}
	}
</script>

<Modal open onclose={close} title={t('history.mask_selection')} maxWidth="560px">
	<form onsubmit={(e) => { e.preventDefault(); void save(); }}>
		<label for="terminal-mask-pattern">{t('history.mask_regex')}</label>
		<input
			id="terminal-mask-pattern"
			type="text"
			bind:this={input}
			bind:value={pattern}
			oninput={() => { error = ''; }}
			disabled={saving}
			autocomplete="off"
			autocapitalize="off"
			spellcheck="false"
			aria-describedby="terminal-mask-description"
		/>
		<p id="terminal-mask-description">{t('history.mask_scope')}</p>
		<p>{t('history.mask_exact_warning')}</p>
		<Button variant="secondary" onclick={useExactText} disabled={saving}>{t('history.mask_exact')}</Button>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
	</form>

	{#snippet actions()}
		<Button variant="secondary" onclick={close}>{t('common.cancel')}</Button>
		<Button variant="primary" onclick={() => void save()} disabled={saving || !pattern.trim()}>{t('common.save')}</Button>
	{/snippet}
</Modal>

<style>
	label {
		display: block;
		font-weight: 500;
		margin-bottom: 6px;
	}

	input {
		width: 100%;
		padding: 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		background: var(--color-bg-secondary);
		color: var(--color-text-primary);
		font-family: monospace;
	}

	p {
		margin: 8px 0;
		color: var(--color-text-secondary);
		font-size: 0.875rem;
	}

	.error {
		color: var(--color-danger);
	}
</style>
