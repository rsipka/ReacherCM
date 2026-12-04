<script lang="ts">
	/** Edit one item's tags: a DevOps item, a saved credential, an SSH key. */
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import TagInput from './TagInput.svelte';
	import { t } from '#lib/state/i18n.svelte.js';

	interface Props {
		open: boolean;
		name: string;
		tags: string[];
		vaultId?: string | null;
		onclose: () => void;
		onsave: (tags: string[]) => void | Promise<void>;
	}

	let { open, name, tags, vaultId = null, onclose, onsave }: Props = $props();
	let draft = $state<string[]>([]);
	let saving = $state(false);

	$effect(() => {
		if (open) draft = [...tags];
	});

	async function save(): Promise<void> {
		saving = true;
		try {
			await onsave(draft);
		} finally {
			saving = false;
		}
	}
</script>

<Modal {open} {onclose} title={t('tags.dialog_title', { name })} maxWidth="440px">
	<TagInput bind:tags={draft} {vaultId} placeholder={t('tags.dialog_placeholder')} disabled={saving} />
	<p class="hint">{t('tags.dialog_hint')}</p>
	{#snippet actions()}
		<Button variant="ghost" onclick={onclose}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={saving} onclick={() => void save()}>{t('common.save')}</Button>
	{/snippet}
</Modal>

<style>
	.hint {
		margin: 8px 0 0;
		font-size: var(--text-2xs);
		color: var(--color-text-secondary);
	}
</style>
