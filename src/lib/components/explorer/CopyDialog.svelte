<script lang="ts">
	/**
	 * F5 Copy and F6 Move of the full-pane file manager, as Total Commander
	 * asks them: what goes, and a target to confirm or change on the way. A
	 * single item's target ends in its name, so a new name there copies or
	 * moves it under that name; on F6 a name alone renames it in place.
	 */
	import { tick } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import type { FileEntry } from '#lib/state/explorer.svelte.js';
	import { hasSeparator, nameSelection, type Side } from '#lib/explorer/copy-target.js';

	interface Props {
		move: boolean;
		items: FileEntry[];
		/** The sides, by name: where they come from and where they go. */
		from: string;
		to: string;
		/** The side they go to, for how its paths are written. */
		toKind: Side;
		/** The target the dialog opens with. */
		initial: string;
		/** Why the last try did not go ahead. */
		error?: string;
		busy?: boolean;
		onsubmit: (target: string) => void;
		oncancel: () => void;
	}

	let { move, items, from, to, toKind, initial, error = '', busy = false, onsubmit, oncancel }: Props = $props();

	// The dialog opens anew for each F5/F6, so its first target is enough.
	// svelte-ignore state_referenced_locally
	let value = $state(initial);
	let one = $derived(items.length === 1 ? items[0] : undefined);
	/** F6 with a name alone: a rename in place. */
	let renaming = $derived(move && !!one && value.trim() !== '' && !hasSeparator(toKind, value.trim()));
	let what = $derived(one ? t('files.one_item', { name: one.name }) : t('files.n_items', { count: items.length }));
	let hint = $derived(!one ? t('files.copy_hint_many', { where: to }) : move ? t('files.move_hint', { where: to }) : t('files.copy_hint'));

	/** The name is selected, without its extension, ready to be typed over. */
	function selectName(node: HTMLInputElement): void {
		void tick().then(() => {
			node.focus();
			if (one) node.setSelectionRange(...nameSelection(node.value, one.isDirectory));
			else node.select();
		});
	}
</script>

<Modal open={true} onclose={oncancel} title={move ? t('files.move_title') : t('files.copy_title')} maxWidth="560px">
	<form class="copy-form" onsubmit={(e) => { e.preventDefault(); if (!busy) onsubmit(value); }}>
		<p class="what">{move ? t('files.move_what', { what, from }) : t('files.copy_what', { what, from })}</p>
		{#if one}<p class="src" title={one.path}>{one.path}</p>{/if}
		<label>
			<span>{t('files.copy_target', { where: to })}</span>
			<input type="text" bind:value use:selectName spellcheck="false" autocomplete="off" />
		</label>
		<p class="note dim">{hint}</p>
		{#if error}<p class="note error" role="alert">{error}</p>{/if}
		<div class="actions">
			<Button variant="ghost" size="sm" type="button" onclick={oncancel}>{t('common.cancel')}</Button>
			<Button variant="primary" size="sm" type="submit" disabled={busy || !value.trim()}>
				{renaming ? t('explorer.rename') : move ? t('files.move') : t('files.copy')}
			</Button>
		</div>
	</form>
</Modal>

<style>
	.copy-form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.what {
		margin: 0;
		font-size: 13px;
		color: var(--color-text-primary);
		overflow-wrap: anywhere;
	}
	.src {
		margin: -4px 0 0;
		font-family: var(--font-mono, monospace);
		font-size: 12px;
		color: var(--color-text-tertiary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--color-text-secondary);
	}
	input {
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-family: var(--font-mono, monospace);
		font-size: 13px;
		outline: none;
	}
	input:focus {
		border-color: var(--color-accent);
	}
	.note {
		margin: 0;
		font-size: 12px;
		color: var(--color-text-tertiary);
	}
	.note.error {
		color: var(--color-danger);
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
</style>
