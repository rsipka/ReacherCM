<!--
	A folder of the Credentials list, new or saved: its name, the folder it
	sits in (of the same vault) and its icon, as in the app.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import FolderIcon from '#lib/components/sessions/FolderIcon.svelte';
	import { canMoveFolder } from './lib/bulk';
	import { EditError } from './lib/edit';
	import { vaultLabel } from './lib/tree';
	import IconPicker from './IconPicker.svelte';
	import type { CredentialFolder, VaultView } from './lib/vault';

	interface Props {
		vault: VaultView;
		folder: CredentialFolder | null;
		parentId?: string | null;
		onsave: (fields: { name: string; parentId: string | null; icon: string | null; color: string | null }) => Promise<void>;
		oncancel: () => void;
	}
	let { vault, folder, parentId = null, onsave, oncancel }: Props = $props();

	// svelte-ignore state_referenced_locally
	let name = $state(folder?.name ?? '');
	// svelte-ignore state_referenced_locally
	let parent = $state(folder ? (folder.parent_id ?? '') : (parentId ?? ''));
	// svelte-ignore state_referenced_locally
	let icon = $state<string | null>(folder?.icon ?? null);
	// svelte-ignore state_referenced_locally
	let color = $state<string | null>(folder?.color ?? null);
	let picking = $state(false);
	let busy = $state(false);
	let error = $state('');

	const choices = $derived.by(() => {
		const all = vault.credentialFolders ?? [];
		const byId = new Map(all.map((f) => [f.id, f]));
		const path = (f: CredentialFolder) => {
			const names: string[] = [];
			const seen = new Set<string>();
			let c: CredentialFolder | undefined = f;
			while (c && !seen.has(c.id)) {
				seen.add(c.id);
				names.unshift(c.name);
				c = c.parent_id ? byId.get(c.parent_id) : undefined;
			}
			return names.join(' / ');
		};
		return all
			.filter((f) => !folder || canMoveFolder(all, folder.id, f.id))
			.map((f) => ({ id: f.id, path: path(f) }))
			.sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	});

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (!name.trim()) {
			error = t('web.edit_name_required');
			return;
		}
		busy = true;
		try {
			await onsave({ name: name.trim(), parentId: parent || null, icon, color });
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

<form class="editor card" onsubmit={save}>
	<h2>{folder ? t('credential.rename_folder') : t('credential.new_folder')}</h2>
	<p class="muted">{vaultLabel(vault)}{vault.organization ? ` · ${vault.organization}` : ''}</p>
	<div class="name-row">
		<button type="button" class="icon-button" title={t('folder.icon')} aria-label={t('folder.icon')} aria-expanded={picking} onclick={() => (picking = !picking)}>
			<FolderIcon {icon} {color} size={18} />
		</button>
		<label>
			<span>{t('credential.folder_name')}</span>
			<!-- svelte-ignore a11y_autofocus -->
			<input bind:value={name} placeholder={t('credential.folder_name_placeholder')} required autofocus />
		</label>
	</div>
	{#if picking}<IconPicker bind:icon bind:color {name} />{/if}
	<label>
		<span>{t('credential.folder')}</span>
		<select bind:value={parent}>
			<option value="">{t('credential.folder_top')}</option>
			{#each choices as c (c.id)}<option value={c.id}>{c.path}</option>{/each}
		</select>
	</label>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="row">
		<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
		<button type="button" onclick={oncancel} disabled={busy}>{t('web.cancel')}</button>
	</div>
</form>

<style>
	.editor {
		align-items: stretch;
	}
	h2,
	p {
		margin: 0;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	input,
	select {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
	}
	.name-row {
		display: flex;
		gap: 8px;
		align-items: flex-end;
	}
	.name-row label {
		flex: 1;
	}
	.icon-button {
		width: 34px;
		height: 32px;
		display: grid;
		place-items: center;
		padding: 0;
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
