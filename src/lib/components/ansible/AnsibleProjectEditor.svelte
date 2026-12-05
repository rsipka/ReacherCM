<script lang="ts">
	import { isMobile } from '#lib/platform.js';
	import { devopsDeviceFolder } from '#lib/ipc/devops-server.js';
	import type { AnsibleProject } from '#lib/ipc/ansible.js';
	import { createProject } from '#lib/state/ansible.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { open } from '@tauri-apps/plugin-dialog';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		/** Drawn in place (New session's DevOps and Databases tabs), not as a dialog. */
		inline?: boolean;
		open: boolean;
		onclose: () => void;
		oncreate: (project: AnsibleProject) => void;
	}

	let { open: isOpen, inline = false, onclose, oncreate }: Props = $props();

	let name = $state('');
	let path = $state('');
	let description = $state('');
	let loading = $state(false);

	// A phone or tablet keeps a new project's files in the app's own
	// storage: there is no folder to choose.
	const mobile = isMobile();
	let canSubmit = $derived(name.trim().length > 0 && (mobile || path.trim().length > 0) && !loading);

	function resetForm() {
		name = '';
		path = '';
		description = '';
		loading = false;
	}

	function handleClose() {
		resetForm();
		onclose();
	}

	async function browsePath() {
		try {
			const selected = await open({ directory: true });
			if (selected) {
				path = selected as string;
			}
		} catch {
			// User cancelled the dialog
		}
	}

	async function handleSubmit() {
		if (!canSubmit) return;

		loading = true;
		try {
			const where = mobile ? await devopsDeviceFolder('ansible', crypto.randomUUID()) : path.trim();
			const project = await createProject(name.trim(), where, description.trim());
			resetForm();
			oncreate(project);
		} catch {
			loading = false;
		}
	}
</script>

{#snippet body()}
	<form class="form" onsubmit={handleSubmit}>
		<Input label={t('ansible.project_name')} bind:value={name} placeholder={t('ansible.project_name')} />

		{#if !mobile}
		<div class="path-row">
			<div class="path-input">
				<Input label={t('ansible.project_path')} bind:value={path} placeholder={t('ansible.project_path')} />
			</div>
			<Button variant="secondary" size="sm" onclick={browsePath}>
				{t('ansible.browse')}
			</Button>
		</div>
		{/if}

		<Input
			label={t('ansible.project_description')}
			bind:value={description}
			placeholder={t('ansible.project_description')}
		/>
	</form>

{/snippet}

{#snippet acts()}
	{#if !inline}
		<Button variant="secondary" size="sm" onclick={handleClose} disabled={loading}>
			{t('ansible.cancel')}
		</Button>
	{/if}
	<Button variant="primary" size="sm" onclick={handleSubmit} disabled={!canSubmit}>
		{loading ? t('ansible.creating') : t('ansible.create')}
	</Button>
{/snippet}

{#if inline}
	<div class="inline-editor">
		{@render body()}
		<div class="inline-actions">{@render acts()}</div>
	</div>
{:else}
<Modal open={isOpen} onclose={handleClose} title={t('ansible.new_project')}>
	{@render body()}
	{#snippet actions()}{@render acts()}{/snippet}
</Modal>
{/if}

<style>
	.inline-actions {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 16px;
	}

	.form {
		display: flex;
		flex-direction: column;
		gap: 16px;
	}

	.path-row {
		display: flex;
		align-items: flex-end;
		gap: 8px;
	}

	.path-input {
		flex: 1;
	}
</style>
