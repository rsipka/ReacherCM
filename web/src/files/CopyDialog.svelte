<script lang="ts">
	// F5 Copy and F6 Move, as the app asks them (src/lib/components/explorer/
	// CopyDialog.svelte): what goes, and a target to confirm or change. A
	// single item's target ends in its name, so a new name there copies or
	// moves it under that name; on F6 a name alone renames it in place.
	import { tick } from 'svelte';
	import { t } from '../../../src/lib/i18n';
	import { hasSeparator, nameSelection } from '#lib/explorer/copy-target.js';
	import type { FsEntry } from '../lib/files/fs';
	import FileModal from './FileModal.svelte';

	interface Props {
		move: boolean;
		items: FsEntry[];
		/** Full path of a single item. */
		path: string;
		from: string;
		to: string;
		initial: string;
		error?: string;
		busy?: boolean;
		onsubmit: (target: string) => void;
		oncancel: () => void;
	}
	let { move, items, path, from, to, initial, error = '', busy = false, onsubmit, oncancel }: Props = $props();

	// svelte-ignore state_referenced_locally
	let value = $state(initial);
	const one = $derived(items.length === 1 ? items[0] : undefined);
	const renaming = $derived(move && !!one && value.trim() !== '' && !hasSeparator('remote', value.trim()));
	const what = $derived(one ? t('files.one_item', { name: one.name }) : t('files.n_items', { count: items.length }));
	const hint = $derived(!one ? t('files.copy_hint_many', { where: to }) : move ? t('files.move_hint', { where: to }) : t('files.copy_hint'));

	function selectName(node: HTMLInputElement): void {
		void tick().then(() => {
			node.focus();
			if (one) node.setSelectionRange(...nameSelection(node.value, one.dir));
			else node.select();
		});
	}
</script>

<FileModal title={move ? t('files.move_title') : t('files.copy_title')} onclose={oncancel}>
	<form
		class="form"
		onsubmit={(e) => {
			e.preventDefault();
			if (!busy) onsubmit(value);
		}}
	>
		<p>{move ? t('files.move_what', { what, from }) : t('files.copy_what', { what, from })}</p>
		{#if one}<p class="src" title={path}>{path}</p>{/if}
		<label>
			<span>{t('files.copy_target', { where: to })}</span>
			<input type="text" bind:value use:selectName spellcheck="false" autocomplete="off" />
		</label>
		<p class="note">{hint}</p>
		{#if error}<p class="note error" role="alert">{error}</p>{/if}
		<div class="actions">
			<button type="button" onclick={oncancel}>{t('web.cancel')}</button>
			<button class="primary" type="submit" disabled={busy || !value.trim()}>
				{renaming ? t('explorer.rename') : move ? t('files.move') : t('files.copy')}
			</button>
		</div>
	</form>
</FileModal>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	p {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.src {
		margin-top: -4px;
		font-family: ui-monospace, monospace;
		font-size: 12px;
		color: var(--text-2);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	input {
		font-family: ui-monospace, monospace;
	}
	.note {
		font-size: 12px;
		color: var(--text-2);
	}
	.note.error {
		color: var(--danger);
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
</style>
