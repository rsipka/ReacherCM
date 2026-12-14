<!--
	A folder's name and the folder it sits in, new or saved. Its icon,
	colours and order are kept as they are; the app edits those.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError } from './lib/edit';
	import type { Folder, VaultView } from './lib/vault';

	interface Props {
		vault: VaultView;
		/** The saved folder, or null for a new one. */
		folder: Folder | null;
		/** A new folder's parent. */
		parentId?: string | null;
		onsave: (name: string, parentId: string | null) => Promise<void>;
		oncancel: () => void;
	}
	let { vault, folder, parentId = null, onsave, oncancel }: Props = $props();

	// svelte-ignore state_referenced_locally
	let name = $state(folder?.name ?? '');
	// svelte-ignore state_referenced_locally
	let parent = $state<string>(folder ? (folder.parent_id ?? '') : (parentId ?? ''));
	let busy = $state(false);
	let error = $state('');

	/** Folders it may move under: not itself, nor one inside it. */
	const choices = $derived.by(() => {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const chain = (f: Folder) => {
			const ids: string[] = [];
			const names: string[] = [];
			const seen = new Set<string>();
			let current: Folder | undefined = f;
			while (current && !seen.has(current.id)) {
				seen.add(current.id);
				ids.push(current.id);
				names.unshift(current.name);
				current = current.parent_id ? byId.get(current.parent_id) : undefined;
			}
			return { ids, path: names.join(' / ') };
		};
		return vault.folders
			.map((f) => ({ id: f.id, ...chain(f) }))
			.filter((c) => !folder || !c.ids.includes(folder.id))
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
			await onsave(name.trim(), parent || null);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

<form class="editor card" onsubmit={save}>
	<h2>{folder ? t('web.edit_folder_title', { name: folder.name }) : t('web.edit_folder_title_new')}</h2>
	<p class="muted">{vault.name || t('web.vault_unnamed')}{vault.organization ? ` · ${vault.organization}` : ''}</p>
	<label>
		<span>{t('web.edit_name')}</span>
		<!-- svelte-ignore a11y_autofocus -->
		<input bind:value={name} required autofocus />
	</label>
	<label>
		<span>{t('web.edit_parent')}</span>
		<select bind:value={parent}>
			<option value="">{t('web.edit_no_folder')}</option>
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
	h2,
	p {
		margin: 0;
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
