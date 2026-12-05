<!--
	A DevOps project's files in the vault (Ansible, OpenTofu/Terraform):
	what changed here, what changed on another computer, and what changed
	on both. Nothing moves until the
	person says so. "Save to vault" sends this folder's changes, "Get from
	vault" brings the others'; a file changed on both sides is settled one
	at a time, after looking at the difference.
-->
<script lang="ts" module>
	import type { AnsibleSyncReport } from '#lib/ipc/ansible.js';

	/** What the panel shows and does, from the workspace's own store. */
	export interface ProjectSyncApi {
		projectId(): string | null;
		report(): AnsibleSyncReport | null;
		busy(): boolean;
		error(): string | null;
		refresh(): Promise<void>;
		save(paths?: string[]): Promise<void>;
		get(paths?: string[]): Promise<void>;
		vaultNow(): Promise<void>;
		setDir(dir: string): Promise<void>;
		diff(projectId: string, path: string): Promise<{ local: string | null; remote: string | null }>;
	}
</script>

<script lang="ts">
	import { onMount } from 'svelte';
	import { listen } from '@tauri-apps/api/event';
	import { open } from '@tauri-apps/plugin-dialog';
	import { t } from '#lib/state/i18n.svelte.js';
	import type { SyncFileStatus, SyncChange } from '#lib/ipc/ansible.js';
	import { diffLines, foldContext } from '#lib/ansible/diff.js';
	import Button from '#lib/components/shared/Button.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';

	let { api }: { api: ProjectSyncApi } = $props();

	let projectId = $derived(api.projectId());
	let report = $derived(api.report());
	let busy = $derived(api.busy());
	let error = $derived(api.error());
	const refreshSync = () => api.refresh();
	const saveToVault = (paths?: string[]) => api.save(paths);
	const getFromVault = (paths?: string[]) => api.get(paths);
	const syncVaultNow = () => api.vaultNow();

	let conflicts = $derived(report?.files.filter((f) => f.state === 'conflict') ?? []);
	let outgoing = $derived(report?.files.filter((f) => f.state === 'outgoing') ?? []);
	let incoming = $derived(report?.files.filter((f) => f.state === 'incoming') ?? []);
	let same = $derived(report?.files.filter((f) => f.state === 'same') ?? []);
	let showSame = $state(false);

	onMount(() => {
		void refreshSync();
		// Another computer's save arrives with the vault's sync.
		const un = listen('vault-synced', () => void refreshSync());
		return () => {
			void un.then((f) => f());
		};
	});

	async function chooseFolder() {
		try {
			const selected = await open({ directory: true });
			if (selected) {
				await api.setDir(selected as string);
				if (api.report()?.files.some((f) => f.state === 'incoming')) await getFromVault();
			}
		} catch {
			// The dialog was closed.
		}
	}

	function changeText(c: SyncChange | null): string {
		return c ? t(`ansible.sync_change_${c}`) : '';
	}

	function savedLine(f: SyncFileStatus): string {
		if (!f.savedAt) return '';
		const when = new Date(f.savedAt).toLocaleString();
		return f.savedFrom ? t('ansible.sync_saved_from', { when, device: f.savedFrom }) : t('ansible.sync_saved_at', { when });
	}

	function ago(ms: number | null): string {
		if (!ms) return t('ansible.sync_vault_never');
		return new Date(ms).toLocaleString();
	}

	// ---- Diff ---------------------------------------------------------------
	let diffFor = $state<SyncFileStatus | null>(null);
	let diffRows = $state<ReturnType<typeof foldContext>>([]);
	let diffLoading = $state(false);

	async function showDiff(f: SyncFileStatus) {
		if (!projectId) return;
		diffFor = f;
		diffLoading = true;
		diffRows = [];
		try {
			const d = await api.diff(projectId, f.path);
			// The vault's copy is the older side, this folder the newer, unless
			// the change came from the vault.
			diffRows = f.state === 'incoming' ? foldContext(diffLines(d.local, d.remote)) : foldContext(diffLines(d.remote, d.local));
		} catch (e) {
			diffRows = [{ kind: 'del', text: String(e) }];
		} finally {
			diffLoading = false;
		}
	}
</script>

<div class="sync-panel">
	{#if !report}
		<p class="muted">{error ?? t('common.loading')}</p>
	{:else}
		<!-- Where the project is, and how the vault itself syncs. -->
		<div class="where">
			<div class="where-row">
				<span class="label">{t('ansible.sync_folder')}</span>
				<code class="path">{report.dir}</code>
				<Button variant="ghost" size="sm" disabled={busy} onclick={chooseFolder}>{t('ansible.sync_change_folder')}</Button>
			</div>
			<div class="where-row">
				<span class="label">{t('ansible.sync_vault')}</span>
				{#if report.vaultSync.enabled}
					<span class="vault-state" class:bad={!!report.vaultSync.lastError}>
						{#if report.vaultSync.lastError}
							{t('ansible.sync_vault_error', { error: report.vaultSync.lastError })}
						{:else if report.vaultSync.pending > 0}
							{t('ansible.sync_vault_pending', { count: report.vaultSync.pending })}
						{:else}
							{t('ansible.sync_vault_synced', { when: ago(report.vaultSync.lastSync) })}
						{/if}
					</span>
					<Button variant="ghost" size="sm" disabled={busy} onclick={syncVaultNow}>{t('ansible.sync_now')}</Button>
				{:else}
					<span class="vault-state">{t('ansible.sync_vault_local')}</span>
				{/if}
			</div>
		</div>

		{#if error}<p class="msg error">{error}</p>{/if}

		{#if !report.dirExists}
			<div class="msg note big">
				<p>{report.inVault ? t('ansible.sync_not_here') : t('ansible.sync_folder_missing')}</p>
				<Button variant="primary" size="sm" disabled={busy} onclick={chooseFolder}>{t('ansible.sync_choose_folder')}</Button>
			</div>
		{:else}
			<div class="summary">
				<span class="summary-text">
					{#if conflicts.length + outgoing.length + incoming.length === 0}
						{report.inVault ? t('ansible.sync_all_same') : t('ansible.sync_nothing')}
					{:else if !report.inVault}
						{t('ansible.sync_first_save')}
					{:else}
						{t('ansible.sync_summary', { here: outgoing.length, there: incoming.length, both: conflicts.length })}
					{/if}
				</span>
				<span class="spacer"></span>
				<Button variant="ghost" size="sm" disabled={busy} onclick={refreshSync}>{t('ansible.sync_refresh')}</Button>
				<Button variant="secondary" size="sm" disabled={busy || incoming.length === 0} onclick={() => getFromVault()}>
					{t('ansible.sync_get', { count: incoming.length })}
				</Button>
				<Button variant="primary" size="sm" disabled={busy || outgoing.length === 0} onclick={() => saveToVault()}>
					{t('ansible.sync_save', { count: outgoing.length })}
				</Button>
			</div>

			{#if conflicts.length > 0}
				<h3 class="group-title conflict">{t('ansible.sync_group_conflict')}</h3>
				<p class="hint">{t('ansible.sync_conflict_hint')}</p>
				{#each conflicts as f (f.path)}
					<div class="row">
						<code class="file">{f.path}</code>
						<span class="what">{t('ansible.sync_conflict_what', { here: changeText(f.localChange), there: changeText(f.remoteChange) })}</span>
						<span class="when">{savedLine(f)}</span>
						<span class="actions">
							<Button variant="ghost" size="sm" onclick={() => showDiff(f)}>{t('ansible.sync_diff')}</Button>
							<Button variant="secondary" size="sm" disabled={busy} onclick={() => saveToVault([f.path])}>{t('ansible.sync_keep_mine')}</Button>
							<Button variant="secondary" size="sm" disabled={busy} onclick={() => getFromVault([f.path])}>{t('ansible.sync_take_vault')}</Button>
						</span>
					</div>
				{/each}
			{/if}

			{#if outgoing.length > 0}
				<h3 class="group-title">{t('ansible.sync_group_here')}</h3>
				{#each outgoing as f (f.path)}
					<div class="row">
						<code class="file">{f.path}</code>
						<span class="what out">{changeText(f.localChange)}</span>
						<span class="when"></span>
						<span class="actions">
							{#if report.inVault}<Button variant="ghost" size="sm" onclick={() => showDiff(f)}>{t('ansible.sync_diff')}</Button>{/if}
							<Button variant="ghost" size="sm" disabled={busy} onclick={() => saveToVault([f.path])}>{t('ansible.sync_save_one')}</Button>
						</span>
					</div>
				{/each}
			{/if}

			{#if incoming.length > 0}
				<h3 class="group-title">{t('ansible.sync_group_there')}</h3>
				{#each incoming as f (f.path)}
					<div class="row">
						<code class="file">{f.path}</code>
						<span class="what in">{changeText(f.remoteChange)}</span>
						<span class="when">{savedLine(f)}</span>
						<span class="actions">
							<Button variant="ghost" size="sm" onclick={() => showDiff(f)}>{t('ansible.sync_diff')}</Button>
							<Button variant="ghost" size="sm" disabled={busy} onclick={() => getFromVault([f.path])}>{t('ansible.sync_get_one')}</Button>
						</span>
					</div>
				{/each}
			{/if}

			{#if same.length > 0}
				<button type="button" class="same-toggle" onclick={() => (showSame = !showSame)}>
					{showSame ? '▾' : '▸'} {t('ansible.sync_group_same', { count: same.length })}
				</button>
				{#if showSame}
					{#each same as f (f.path)}
						<div class="row same"><code class="file">{f.path}</code><span class="when">{savedLine(f)}</span></div>
					{/each}
				{/if}
			{/if}

			{#if report.skipped.length > 0}
				<p class="hint">{t('ansible.sync_skipped', { files: report.skipped.join(', ') })}</p>
			{/if}
		{/if}
	{/if}
</div>

<Modal open={diffFor !== null} onclose={() => (diffFor = null)} title={diffFor?.path ?? ''} maxWidth="860px">
	{#if diffFor}
		<p class="hint">
			{diffFor.state === 'incoming' ? t('ansible.sync_diff_incoming') : diffFor.state === 'conflict' ? t('ansible.sync_diff_conflict') : t('ansible.sync_diff_outgoing')}
		</p>
	{/if}
	{#if diffLoading}
		<p class="muted">{t('common.loading')}</p>
	{:else}
		<pre class="diff">{#each diffRows as row, i (i)}{#if row.kind === 'fold'}<span class="fold">{t('ansible.sync_diff_fold', { count: row.count })}</span>{:else}<span class={row.kind}>{row.kind === 'add' ? '+ ' : row.kind === 'del' ? '- ' : '  '}{row.text || ' '}</span>{/if}{/each}</pre>
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (diffFor = null)}>{t('ansible.close')}</Button>
	{/snippet}
</Modal>

<style>
	.sync-panel {
		padding: 16px;
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.where {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 10px 12px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
	}

	.where-row {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		font-size: 0.8125rem;
	}

	.label {
		width: 80px;
		flex-shrink: 0;
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--color-text-secondary);
	}

	.path {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 0.75rem;
		color: var(--color-text-primary);
	}

	.vault-state {
		flex: 1;
		color: var(--color-text-secondary);
	}

	.vault-state.bad {
		color: var(--color-danger, #ef4444);
	}

	.summary {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}

	.summary-text {
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.spacer {
		flex: 1;
	}

	.group-title {
		margin: 8px 0 0;
		font-size: 0.75rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--color-text-secondary);
	}

	.group-title.conflict {
		color: var(--color-danger, #ef4444);
	}

	.row {
		display: grid;
		grid-template-columns: minmax(0, 1fr) 160px minmax(0, 240px) 250px;
		align-items: center;
		gap: 10px;
		padding: 4px 8px;
		border-radius: 6px;
		font-size: 0.8125rem;
	}

	.row:hover {
		background: var(--color-surface-hover);
	}

	.row.same {
		grid-template-columns: minmax(0, 1fr) minmax(0, 240px);
		color: var(--color-text-secondary);
	}

	.file {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 0.75rem;
		color: var(--color-text-primary);
	}

	.what {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.what.out {
		color: var(--color-accent);
	}

	.what.in {
		color: var(--color-success, #22c55e);
	}

	.when {
		font-size: 0.6875rem;
		color: var(--color-text-tertiary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.actions {
		display: flex;
		gap: 4px;
		justify-content: flex-end;
	}

	.same-toggle {
		align-self: flex-start;
		background: none;
		border: none;
		padding: 4px 0;
		color: var(--color-text-secondary);
		font-size: 0.75rem;
		cursor: pointer;
	}

	.muted,
	.hint {
		margin: 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.msg {
		margin: 0;
		padding: 8px 10px;
		border-radius: var(--radius-btn);
		font-size: 0.75rem;
	}

	.msg.error {
		color: var(--color-danger, #ef4444);
		background: color-mix(in srgb, var(--color-danger, #ef4444) 10%, transparent);
	}

	.msg.note {
		color: var(--color-text-primary);
		background: var(--color-surface-hover);
	}

	.msg.big {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 10px;
		padding: 14px;
		font-size: 0.8125rem;
	}

	.msg.big p {
		margin: 0;
	}

	.diff {
		margin: 8px 0 0;
		max-height: 60vh;
		overflow: auto;
		padding: 8px 10px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border);
		background: color-mix(in srgb, var(--color-bg-primary) 90%, black);
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
		line-height: 1.5;
		color: var(--color-text-primary);
	}

	.diff .add {
		display: block;
		background: color-mix(in srgb, var(--color-success, #22c55e) 16%, transparent);
	}

	.diff .del {
		display: block;
		background: color-mix(in srgb, var(--color-danger, #ef4444) 16%, transparent);
	}

	.diff .same {
		display: block;
		color: var(--color-text-secondary);
	}

	.diff .fold {
		display: block;
		color: var(--color-text-tertiary);
		font-style: italic;
	}

	@container ansible (max-width: 640px) {
		.row {
			grid-template-columns: minmax(0, 1fr) auto;
		}

		.row .what {
			display: none;
		}

		.row .when {
			display: none;
		}
	}
</style>
