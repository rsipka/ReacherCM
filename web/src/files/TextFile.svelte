<script lang="ts">
	// F3 view and F4 edit of a text file, in the page. Saving writes the
	// whole file back (to a server through a hidden file that takes its
	// place once complete, as uploads do).
	import { tick } from 'svelte';
	import { t } from '../../../src/lib/i18n';
	import FileModal from './FileModal.svelte';

	interface Props {
		name: string;
		path: string;
		text: string;
		edit: boolean;
		/** Read only, or no saving there. */
		canEdit: boolean;
		onsave: (text: string) => Promise<string | null>;
		onclose: () => void;
	}
	let { name, path, text, edit, canEdit, onsave, onclose }: Props = $props();

	// svelte-ignore state_referenced_locally
	let value = $state(text);
	// svelte-ignore state_referenced_locally
	let saved = $state(text);
	// svelte-ignore state_referenced_locally
	let editing = $state(edit && canEdit);
	let wrap = $state(false);
	let busy = $state(false);
	let message = $state('');
	let failed = $state(false);
	let area: HTMLTextAreaElement | undefined = $state();
	let asking = $state(false);
	const lines = $derived(value.split('\n').length - (value.endsWith('\n') ? 1 : 0));
	const changed = $derived(value !== saved);

	$effect(() => {
		if (area) void tick().then(() => area?.focus());
	});

	async function save() {
		if (busy || !changed) return;
		busy = true;
		message = '';
		const now = value;
		const error = await onsave(now);
		busy = false;
		failed = !!error;
		if (error) {
			message = error;
			return;
		}
		saved = now;
		message = t('web.files_saved', { name });
	}

	function close() {
		if (changed && !asking) {
			asking = true;
			return;
		}
		onclose();
	}

	function keys(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 's') {
			e.preventDefault();
			void save();
		} else if (e.key === 'F4' && canEdit && !editing) {
			e.preventDefault();
			editing = true;
		} else if (e.key === 'F3' || e.key === 'F10') {
			e.preventDefault();
			close();
		}
	}
</script>

<FileModal title={name} wide onclose={close}>
	{#snippet tools()}
		<span class="muted small">{t('files.lines', { count: lines })}</span>
		<label class="small"><input type="checkbox" bind:checked={wrap} /> {t('files.wrap')}</label>
		{#if editing}
			<button class="primary" onclick={save} disabled={busy || !changed}>{t('web.files_save')}</button>
		{:else if canEdit}
			<button onclick={() => (editing = true)}>{t('explorer.edit')}</button>
		{/if}
	{/snippet}
	<p class="path muted small" title={path}>{path}</p>
	{#if asking}
		<div class="ask" role="alert">
			<span>{t('web.files_unsaved')}</span>
			<button class="danger" onclick={onclose}>{t('web.files_discard')}</button>
			<button onclick={() => (asking = false)}>{t('web.cancel')}</button>
		</div>
	{/if}
	{#if message}<p class="small" class:error={failed}>{message}</p>{/if}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="text" onkeydown={keys}>
		<textarea bind:this={area} bind:value readonly={!editing} class:wrap spellcheck="false" aria-label={name}></textarea>
	</div>
</FileModal>

<style>
	.text {
		flex: 1;
		display: flex;
		min-height: 0;
	}
	textarea {
		flex: 1;
		min-height: 200px;
		width: 100%;
		resize: none;
		font-family: ui-monospace, monospace;
		font-size: 13px;
		line-height: 1.4;
		white-space: pre;
		overflow: auto;
		tab-size: 4;
	}
	textarea.wrap {
		white-space: pre-wrap;
	}
	.path {
		margin: 0;
		font-family: ui-monospace, monospace;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.small {
		font-size: 12px;
		margin: 0;
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
	}
	.danger {
		color: var(--danger);
	}
	.ask {
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
	}
	label {
		display: flex;
		gap: 4px;
		align-items: center;
	}
</style>
