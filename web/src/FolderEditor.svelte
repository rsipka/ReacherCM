<!--
	A folder, new or saved, with what the app's folder menu sets: its name,
	the folder it sits in, its icon and colour, the tab colour of the
	sessions inside, and their login (a saved credential, or in a shared
	vault each person's own, with the reader's own choice). Its order and
	whatever else it has are kept as they are.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError, type MyLogin } from './lib/edit';
	import { canMoveFolder, PERSONAL } from './lib/bulk';
	import { prefs } from './lib/prefs.svelte';
	import { inheritedTabColor, type TabColorFolder } from '#lib/sessions/tab-colors.js';
	import FolderIcon from '#lib/components/sessions/FolderIcon.svelte';
	import IconPicker from './IconPicker.svelte';
	import TabColors from './TabColors.svelte';
	import type { Folder, VaultView } from './lib/vault';

	export interface FolderFields {
		name: string;
		parentId: string | null;
		icon: string | null;
		color: string | null;
		tabColor: string | null;
		/** A saved credential's id, 'personal', or null for none. */
		credentialId: string | null;
	}

	interface Props {
		vault: VaultView;
		/** The saved folder, or null for a new one. */
		folder: Folder | null;
		/** A new folder's parent. */
		parentId?: string | null;
		/** The account's own vault: the reader's own logins. */
		personalVault?: VaultView;
		/** `myLogin` is set when the reader's own login changed. */
		onsave: (fields: FolderFields, myLogin?: MyLogin) => Promise<void>;
		oncancel: () => void;
	}
	let { vault, folder, parentId = null, personalVault, onsave, oncancel }: Props = $props();

	const DEFAULT_KEY = '@default';
	// svelte-ignore state_referenced_locally
	const raw: Record<string, any> = folder?.raw ?? {};
	// svelte-ignore state_referenced_locally
	let name = $state(folder?.name ?? '');
	// svelte-ignore state_referenced_locally
	let parent = $state<string>(folder ? (folder.parent_id ?? '') : (parentId ?? ''));
	let icon = $state<string | null>(typeof raw.icon === 'string' ? raw.icon : null);
	let color = $state<string | null>(typeof raw.color === 'string' ? raw.color : null);
	let tabColor = $state<string | null>(typeof raw.tab_color === 'string' ? raw.tab_color : null);
	let credentialId = $state<string>(typeof raw.credential_id === 'string' ? raw.credential_id : '');
	let picking = $state(false);
	let busy = $state(false);
	let error = $state('');

	/** Folders it may move under: not itself, nor one inside it. */
	const choices = $derived.by(() => {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const path = (f: Folder) => {
			const names: string[] = [];
			const seen = new Set<string>();
			let current: Folder | undefined = f;
			while (current && !seen.has(current.id)) {
				seen.add(current.id);
				names.unshift(current.name);
				current = current.parent_id ? byId.get(current.parent_id) : undefined;
			}
			return names.join(' / ');
		};
		return vault.folders
			.filter((f) => !folder || canMoveFolder(vault.folders, folder.id, f.id))
			.map((f) => ({ id: f.id, path: path(f) }))
			.sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	});

	// svelte-ignore state_referenced_locally
	const credentials = [...vault.credentials.values()]
		.filter((c) => typeof c.id === 'string')
		.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }));
	const missing = $derived(!!credentialId && credentialId !== PERSONAL && !vault.credentials.has(credentialId));

	/** The colour the sessions inside get from the folders above. */
	const inherited = $derived.by(() => {
		const map = new Map<string, TabColorFolder>(
			vault.folders.map((f) => [f.id, { id: f.id, parent_id: f.parent_id, tab_color: f.raw?.tab_color ?? null, color: f.color ?? null }])
		);
		const source = prefs.tabColors === 'off' ? 'set' : prefs.tabColors;
		return inheritedTabColor(parent || null, map, source)?.css ?? null;
	});

	// The reader's own login, for a folder that asks each person.
	// svelte-ignore state_referenced_locally
	const myCredentials = [...(personalVault?.credentials.values() ?? [])]
		.filter((c) => typeof c.id === 'string' && !c.vault_id)
		.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }));
	// svelte-ignore state_referenced_locally
	const saved = folder ? (personalVault?.loginChoices?.get(folder.id) ?? '') : '';
	let mine = $state(saved);

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (!name.trim()) {
			error = t('web.edit_name_required');
			return;
		}
		busy = true;
		try {
			const myLogin = folder && credentialId === PERSONAL && mine !== saved ? { target: folder.id, credentialId: mine || null } : undefined;
			await onsave({ name: name.trim(), parentId: parent || null, icon, color, tabColor, credentialId: credentialId || null }, myLogin);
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
	<div class="name-row">
		<button type="button" class="icon-button" title={t('folder.icon')} aria-label={t('folder.icon')} aria-expanded={picking} onclick={() => (picking = !picking)}>
			<FolderIcon {icon} {color} size={18} />
		</button>
		<label>
			<span>{t('web.edit_name')}</span>
			<!-- svelte-ignore a11y_autofocus -->
			<input bind:value={name} required autofocus />
		</label>
	</div>
	{#if picking}
		<IconPicker bind:icon bind:color {name} />
	{/if}
	<label>
		<span>{t('web.edit_parent')}</span>
		<select bind:value={parent}>
			<option value="">{t('web.edit_no_folder')}</option>
			{#each choices as c (c.id)}<option value={c.id}>{c.path}</option>{/each}
		</select>
	</label>
	<label>
		<span>{t('credential.folder_menu')}</span>
		<select bind:value={credentialId}>
			<option value="">{t('credential.folder_none')}</option>
			{#if !vault.personal || credentialId === PERSONAL}
				<option value={PERSONAL}>{t('credential.personal_login')}</option>
			{/if}
			{#each credentials as c (c.id)}<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>{/each}
			{#if missing}<option value={credentialId}>{t('credential.missing')}</option>{/if}
		</select>
		{#if credentialId === PERSONAL}<small class="hint">{t('credential.personal_hint')}</small>{/if}
	</label>
	{#if credentialId === PERSONAL && folder}
		<label>
			<span>{t('credential.personal_pick_title')}</span>
			<select bind:value={mine} disabled={!personalVault}>
				<option value="">{t('web.edit_personal_none')}</option>
				{#each myCredentials as c (c.id)}<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>{/each}
				<option value={DEFAULT_KEY}>{t('credential.personal_default_key')}</option>
				{#if mine && mine !== DEFAULT_KEY && !myCredentials.some((c) => c.id === mine)}<option value={mine}>{t('credential.missing')}</option>{/if}
			</select>
			{#if mine === DEFAULT_KEY}<small class="hint">{t('credential.personal_default_key_desc')}</small>{/if}
		</label>
	{/if}
	<TabColors bind:value={tabColor} {inherited} label={t('tabcolor.folder_menu')} inheritLabel={t('tabcolor.inherit_parent')} />
	<small class="hint">{t('tabcolor.folder_hint')}</small>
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
	.hint {
		color: var(--text-2);
		font-size: 11px;
		margin-top: -6px;
	}
	label .hint {
		margin-top: 0;
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
