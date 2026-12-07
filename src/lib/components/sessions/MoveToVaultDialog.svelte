<!--
	Move sessions to another vault: this device's Private sessions, a
	personal vault or a shared one. The sessions go into a folder of the
	target vault (or none), since a folder holds one vault's sessions only.
	Saved credentials they use are copied along unless the person says not
	to; then each session keeps its own login. See session_vault_move.rs.
-->
<script lang="ts">
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import FolderIcon from './FolderIcon.svelte';
	import { faLaptop, faLock, faUsers } from '@fortawesome/free-solid-svg-icons';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { vaultState } from '#lib/state/vault.svelte.js';
	import { folderPath, foldersInVault, vaultOf } from '#lib/sessions/folder-tree.js';
	import { sessionMoveToVault, type Folder, type SessionConfig } from '#lib/ipc/sessions.js';
	import { PERSONAL_LOGIN } from '#lib/ipc/savedCredentials.js';

	interface Props {
		/** The sessions to move; null closes the dialog. */
		sessionIds: string[] | null;
		sessions: SessionConfig[];
		folders: Folder[];
		onclose: () => void;
		/** Something moved: the list reloads. */
		onmoved: () => void;
	}

	let { sessionIds, sessions, folders, onclose, onmoved }: Props = $props();

	/** The vault picked: undefined none yet, null Private (this device). */
	let target = $state<string | null | undefined>(undefined);
	let folderId = $state('');
	let copyCredentials = $state(true);
	let busy = $state(false);

	let moving = $derived.by(() => {
		const ids = new Set(sessionIds ?? []);
		return sessions.filter((s) => ids.has(s.id));
	});
	/** The vaults these sessions are in now. */
	let fromVaults = $derived(new Set(moving.map(vaultOf)));

	const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
	let userVaults = $derived(vaultState.vaultList.filter((v) => !v.name.startsWith('__')));
	let choices = $derived([
		{ id: null as string | null, name: t('vault.private_this_device'), shared: false, device: true, unreachable: false },
		...userVaults
			.filter((v) => v.vaultType !== 'shared')
			.sort(byName)
			.map((v) => ({ id: v.id as string | null, name: v.name, shared: false, device: false, unreachable: !!v.unreachable })),
		...userVaults
			.filter((v) => v.vaultType === 'shared')
			.sort(byName)
			.map((v) => ({ id: v.id as string | null, name: v.name, shared: true, device: false, unreachable: !!v.unreachable }))
	]);
	let chosen = $derived(target === undefined ? undefined : choices.find((c) => c.id === target));
	let targetFolders = $derived(target === undefined ? [] : foldersInVault(folders, target));

	/** Whether any of them logs in with a saved credential that may need
	 *  copying: its own, its folder's, or a jump host's. */
	let usesCredentials = $derived(
		moving.some(
			(s) =>
				(s.credential && !s.credential.missing && s.credential.id !== PERSONAL_LOGIN) ||
				(s.jump_chain ?? []).some((j) => j.credential_id && j.credential_id !== 'own' && j.credential_id !== PERSONAL_LOGIN)
		)
	);
	/** All of them are in the picked vault already. */
	let alreadyThere = $derived(target !== undefined && fromVaults.size === 1 && fromVaults.has(target));

	$effect(() => {
		if (!sessionIds) return;
		target = undefined;
		folderId = '';
		copyCredentials = true;
		busy = false;
	});

	function pick(id: string | null): void {
		target = id;
		folderId = '';
	}

	async function confirm(): Promise<void> {
		if (!sessionIds || target === undefined || alreadyThere || busy) return;
		busy = true;
		try {
			const r = await sessionMoveToVault(sessionIds, target, folderId || null, copyCredentials);
			const name = chosen?.name ?? '';
			let text = t('session.vault_moved', { count: String(r.moved), vault: name });
			if (r.credentials_copied) text += ' ' + t('session.vault_moved_creds_copied', { count: String(r.credentials_copied) });
			if (r.credentials_unlinked) text += ' ' + t('session.vault_moved_creds_unlinked', { count: String(r.credentials_unlinked) });
			addToast(text, r.moved ? 'success' : 'info');
			onmoved();
			onclose();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
		}
	}
</script>

<Modal open={sessionIds !== null} {onclose} title={t('session.vault_move_title', { count: String(sessionIds?.length ?? 0) })} maxWidth="440px" fullOnPhone>
	<div class="vm-body">
		<div class="vm-label">{t('session.vault_move_to')}</div>
		<div class="vm-list" role="radiogroup" aria-label={t('session.vault_move_to')}>
			{#each choices as c (c.id ?? '__device__')}
				{@const here = fromVaults.size === 1 && fromVaults.has(c.id)}
				<button
					type="button"
					role="radio"
					aria-checked={target === c.id}
					class="vm-option"
					class:chosen={target === c.id}
					disabled={here || c.unreachable}
					title={c.unreachable ? t('vault.unreachable') : undefined}
					onclick={() => pick(c.id)}
				>
					<FaIcon icon={c.device ? faLaptop : c.shared ? faUsers : faLock} size={12} />
					<span class="vm-name">{c.name}</span>
					{#if here}<span class="vm-meta">{t('session.vault_current')}</span>{:else if c.shared}<span class="vm-meta">{t('vault.shared')}</span>{/if}
				</button>
			{/each}
		</div>

		{#if target !== undefined}
			<label class="vm-label" for="vm-folder">{t('session.move_to_folder')}</label>
			<select id="vm-folder" class="vm-select" bind:value={folderId}>
				<option value="">{t('session.vault_no_folder')}</option>
				{#each targetFolders as f (f.id)}
					<option value={f.id}>{folderPath(f.id, folders)}</option>
				{/each}
			</select>
			{#if usesCredentials}
				<label class="vm-check">
					<input type="checkbox" bind:checked={copyCredentials} />
					<span>{t('session.vault_copy_credentials')}</span>
				</label>
				<p class="vm-hint">{copyCredentials ? t('session.vault_copy_credentials_hint') : t('session.vault_unlink_credentials_hint')}</p>
			{/if}
			{#if chosen?.shared}
				<p class="vm-hint vm-warn">{t('session.vault_shared_warning')}</p>
			{/if}
			{#if fromVaults.size > 1}
				<p class="vm-hint">{t('session.vault_from_several')}</p>
			{/if}
		{/if}
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={onclose}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={target === undefined || alreadyThere || busy} onclick={() => void confirm()}>
			{t('session.move_n', { count: String(sessionIds?.length ?? 0) })}
		</Button>
	{/snippet}
</Modal>

<style>
	.vm-body {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.vm-label {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-secondary);
	}
	.vm-list {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: min(280px, 40vh);
		overflow-y: auto;
	}
	.vm-option {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		min-height: 34px;
		padding: 6px 10px;
		border: 1px solid transparent;
		border-radius: 6px;
		background: none;
		color: var(--color-text-primary);
		font: inherit;
		font-size: 0.8125rem;
		text-align: left;
		cursor: pointer;
	}
	.vm-option:hover:not(:disabled) {
		background: var(--color-surface-hover);
	}
	.vm-option:disabled {
		opacity: 0.55;
		cursor: default;
	}
	.vm-option.chosen {
		border-color: var(--color-accent);
		background: color-mix(in srgb, var(--color-accent) 14%, transparent);
	}
	.vm-name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.vm-meta {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}
	.vm-select {
		width: 100%;
		min-height: 32px;
		padding: 5px 9px;
		border-radius: 6px;
		border: 1px solid var(--color-border);
		background: var(--color-bg-secondary);
		color: var(--color-text-primary);
		font: inherit;
		font-size: 0.8125rem;
	}
	.vm-check {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 0.8125rem;
		cursor: pointer;
	}
	.vm-hint {
		margin: 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}
	.vm-warn {
		color: var(--color-warning, var(--color-text-secondary));
	}
	@media (pointer: coarse) {
		.vm-option {
			min-height: 44px;
		}
	}
</style>
