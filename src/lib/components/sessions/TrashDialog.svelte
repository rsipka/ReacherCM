<!--
	The Trash: sessions deleted in the last 30 days, in the vaults the list
	shows. Each one can be restored, into the folder it was in when that
	folder still exists or any other folder of its vault, or deleted for
	good; the whole Trash can be emptied. Every vault keeps its own Trash,
	encrypted and synced with it, so this lists the same on every device.
-->
<script lang="ts">
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import { faRotateLeft, faTrashCan } from '@fortawesome/free-solid-svg-icons';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { vaultState, ALL_VAULTS, type VaultFilter } from '#lib/state/vault.svelte.js';
	import { folderPath, foldersInVault, vaultOf } from '#lib/sessions/folder-tree.js';
	import { sessionTrashList, sessionTrashRestore, sessionTrashDelete, TRASH_DAYS, type TrashedSession, type Folder } from '#lib/ipc/sessions.js';
	import { trashDaysLeft, restoreChoice } from '#lib/sessions/trash.js';

	interface Props {
		open: boolean;
		onclose: () => void;
		/** The vault the session list shows; the Trash shows the same. */
		vaultFilter: VaultFilter;
		folders: Folder[];
		/** Something was restored: the list reloads. */
		onrestored: () => void;
	}

	let { open, onclose, vaultFilter, folders, onrestored }: Props = $props();

	let items = $state<TrashedSession[]>([]);
	let loading = $state(false);
	/** The row whose Restore panel is open, and the folder picked there ('' = none). */
	let restoring = $state<string | null>(null);
	let target = $state('');
	let confirmDelete = $state<string | null>(null);
	let confirmEmpty = $state(false);
	let busy = $state(false);

	let shown = $derived(vaultFilter === ALL_VAULTS ? items : items.filter((i) => vaultOf(i.session) === vaultFilter));

	async function load(): Promise<void> {
		loading = true;
		try {
			items = await sessionTrashList();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		if (!open) return;
		restoring = null;
		confirmDelete = null;
		confirmEmpty = false;
		void load();
	});

	function vaultName(item: TrashedSession): string {
		const id = vaultOf(item.session);
		return id ? (vaultState.vaults.get(id)?.name ?? '') : t('vault.private');
	}

	function foldersFor(item: TrashedSession): Folder[] {
		return foldersInVault(folders, vaultOf(item.session))
			.map((f) => ({ ...f, name: folderPath(f.id, folders) }))
			.sort((a, b) => a.name.localeCompare(b.name));
	}

	function originalExists(item: TrashedSession): boolean {
		return restoreChoice(item.session.folder_id, foldersFor(item)) !== '';
	}

	function startRestore(item: TrashedSession): void {
		confirmDelete = null;
		restoring = item.session.id;
		target = restoreChoice(item.session.folder_id, foldersFor(item));
	}

	async function restore(item: TrashedSession): Promise<void> {
		busy = true;
		try {
			await sessionTrashRestore(item.session.id, target || null);
			items = items.filter((i) => i.session.id !== item.session.id);
			restoring = null;
			addToast(t('trash.restored', { name: item.session.name }), 'success');
			onrestored();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
		}
	}

	async function deleteForever(ids: string[]): Promise<void> {
		busy = true;
		try {
			const n = await sessionTrashDelete(ids);
			items = items.filter((i) => !ids.includes(i.session.id));
			addToast(t('trash.deleted_forever', { count: String(n) }), 'success');
		} catch (e) {
			addToast(String(e), 'error');
			await load();
		} finally {
			busy = false;
			confirmDelete = null;
			confirmEmpty = false;
		}
	}

	function when(ms: number): string {
		return new Date(ms).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
	}
</script>

<Modal {open} {onclose} title={t('trash.title')} maxWidth="560px" fullOnPhone>
	<p class="trash-note">{t('trash.note', { days: String(TRASH_DAYS) })}</p>

	{#if loading && items.length === 0}
		<p class="trash-empty">{t('common.loading')}</p>
	{:else if shown.length === 0}
		<p class="trash-empty">{t('trash.empty')}</p>
	{:else}
		<ul class="trash-list">
			{#each shown as item (item.session.id)}
				{@const left = trashDaysLeft(item.purge_at, Date.now())}
				<li class="trash-row">
					<div class="trash-main">
						<div class="trash-text">
							<span class="trash-name">{item.session.name}</span>
							<span class="trash-host">{item.session.username ? item.session.username + '@' : ''}{item.session.host}</span>
							<span class="trash-meta">
								{#if vaultFilter === ALL_VAULTS}<span class="trash-vault">{vaultName(item)}</span>{/if}
								{#if item.folder_path}<span>{t('trash.from_folder', { folder: item.folder_path })}</span>{/if}
								<span>{t('trash.deleted_on', { date: when(item.trashed_at) })}</span>
								<span class:soon={left <= 3}>{t('trash.days_left', { count: String(left) })}</span>
							</span>
						</div>
						<div class="trash-actions">
							<button type="button" class="trash-btn" disabled={busy} onclick={() => (restoring === item.session.id ? (restoring = null) : startRestore(item))} aria-expanded={restoring === item.session.id}>
								<FaIcon icon={faRotateLeft} size={11} />
								<span>{t('trash.restore')}</span>
							</button>
							<button type="button" class="trash-btn danger" disabled={busy} onclick={() => { restoring = null; confirmDelete = item.session.id; }} title={t('trash.delete_forever')} aria-label={t('trash.delete_forever_name', { name: item.session.name })}>
								<FaIcon icon={faTrashCan} size={11} />
							</button>
						</div>
					</div>

					{#if restoring === item.session.id}
						<form class="trash-panel" onsubmit={(e) => { e.preventDefault(); void restore(item); }}>
							<label class="trash-label" for="trash-folder-{item.session.id}">{t('trash.restore_to')}</label>
							<select id="trash-folder-{item.session.id}" class="trash-select" bind:value={target} disabled={busy}>
								<option value="">{t('session.no_folder')}</option>
								{#each foldersFor(item) as folder (folder.id)}
									<option value={folder.id}>{folder.name}{folder.id === item.session.folder_id ? ` ${t('trash.original')}` : ''}</option>
								{/each}
							</select>
							{#if item.session.folder_id && !originalExists(item)}
								<p class="trash-hint">{t('trash.folder_gone', { folder: item.folder_path ?? '' })}</p>
							{/if}
							<div class="trash-panel-actions">
								<Button variant="ghost" size="sm" onclick={() => (restoring = null)}>{t('common.cancel')}</Button>
								<Button variant="primary" size="sm" type="submit" disabled={busy}>{t('trash.restore')}</Button>
							</div>
						</form>
					{:else if confirmDelete === item.session.id}
						<div class="trash-panel confirm">
							<span>{t('trash.delete_forever_confirm', { name: item.session.name })}</span>
							<div class="trash-panel-actions">
								<Button variant="ghost" size="sm" onclick={() => (confirmDelete = null)}>{t('common.cancel')}</Button>
								<Button variant="danger" size="sm" disabled={busy} onclick={() => void deleteForever([item.session.id])}>{t('trash.delete_forever')}</Button>
							</div>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}

	{#snippet actions()}
		{#if confirmEmpty}
			<span class="trash-empty-confirm">{t('trash.empty_confirm', { count: String(shown.length) })}</span>
			<Button variant="ghost" onclick={() => (confirmEmpty = false)}>{t('common.cancel')}</Button>
			<Button variant="danger" disabled={busy} onclick={() => void deleteForever(shown.map((i) => i.session.id))}>{t('trash.empty_now')}</Button>
		{:else}
			<Button variant="danger" disabled={busy || shown.length === 0} onclick={() => (confirmEmpty = true)}>{t('trash.empty_trash')}</Button>
			<Button variant="secondary" onclick={onclose}>{t('common.close')}</Button>
		{/if}
	{/snippet}
</Modal>

<style>
	.trash-note {
		margin: 0 0 12px;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
	}

	.trash-empty {
		margin: 24px 0;
		text-align: center;
		color: var(--color-text-secondary);
		font-size: 0.8125rem;
	}

	.trash-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.trash-row {
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn, 6px);
		padding: 8px 10px;
	}

	.trash-main {
		display: flex;
		align-items: center;
		gap: 8px;
	}

	.trash-text {
		flex: 1 1 auto;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}

	.trash-name {
		font-size: 0.8125rem;
		font-weight: 500;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.trash-host {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.trash-meta {
		display: flex;
		flex-wrap: wrap;
		gap: 2px 10px;
		font-size: 0.6875rem;
		color: var(--color-text-tertiary, var(--color-text-secondary));
	}

	.trash-vault {
		font-weight: 500;
	}

	.soon {
		color: var(--color-danger);
	}

	.trash-actions {
		flex: 0 0 auto;
		display: flex;
		gap: 4px;
	}

	.trash-btn {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		min-height: 28px;
		padding: 0 10px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn, 6px);
		background: transparent;
		color: var(--color-text-primary);
		font-size: 0.75rem;
		cursor: pointer;
	}

	.trash-btn:hover:not(:disabled) {
		background: var(--color-bg-hover, rgba(127, 127, 127, 0.12));
	}

	.trash-btn.danger {
		color: var(--color-danger);
	}

	.trash-btn:disabled {
		opacity: 0.5;
		cursor: default;
	}

	.trash-panel {
		margin-top: 8px;
		padding-top: 8px;
		border-top: 1px solid var(--color-border);
		display: flex;
		flex-direction: column;
		gap: 6px;
		font-size: 0.75rem;
	}

	.trash-label {
		color: var(--color-text-secondary);
	}

	.trash-select {
		width: 100%;
		min-height: 30px;
		padding: 4px 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn, 6px);
		background: var(--color-bg-secondary, transparent);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
	}

	.trash-hint {
		margin: 0;
		color: var(--color-text-secondary);
	}

	.trash-panel-actions {
		display: flex;
		justify-content: flex-end;
		gap: 6px;
	}

	.trash-empty-confirm {
		margin-right: auto;
		font-size: 0.8125rem;
		color: var(--color-danger);
	}

	@media (max-width: 600px) {
		.trash-main {
			align-items: flex-start;
		}

		.trash-btn {
			min-height: 36px;
		}
	}
</style>
