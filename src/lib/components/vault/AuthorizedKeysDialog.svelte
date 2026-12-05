<!--
	The keys a server accepts for the user a connection is logged in as: every
	line of its authorized_keys files, matched against the keys in this vault.

	Read-only. The probe runs over the open connection and changes nothing on
	the server (see src-tauri/src/ssh/authorized_keys.rs).
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import {
		sshAuthorizedKeysRead,
		sshKeyList,
		type AuthorizedKeyEntry,
		type AuthorizedKeysReport,
		type StoredKeyInfo
	} from '#lib/ipc/sshkeys.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import SshKeyDeploy from './SshKeyDeploy.svelte';
	import AuthorizedKeysOverview from './AuthorizedKeysOverview.svelte';
	import { algoLabel } from '#lib/sessions/authorized-overview.js';

	interface Props {
		connectionId: string;
		/** The session or host, for the title. */
		label: string;
		/** The vault key this session logs in with, if any: marked in the list. */
		sessionKeyId?: string;
		/** The saved session, to start the many-servers view with. */
		sessionId?: string;
		onclose: () => void;
	}
	let { connectionId, label, sessionKeyId, sessionId, onclose }: Props = $props();
	/** The many-servers view, opened from here. */
	let more = $state(false);

	let report = $state<AuthorizedKeysReport | null>(null);
	let keys = $state<StoredKeyInfo[]>([]);
	let loading = $state(true);
	/** A line being removed from servers: a vault key, or one not kept here. */
	let removing = $state<{ key?: StoredKeyInfo; foreign?: { line: string; label: string } } | null>(null);

	function removeEverywhere(entry: AuthorizedKeyEntry): void {
		if (!entry.key) return;
		const own = mine(entry);
		removing = own ? { key: own } : { foreign: { line: entry.comment ? `${entry.key} ${entry.comment}` : entry.key, label: entry.comment || entry.fingerprint || entry.key.slice(0, 24) } };
	}
	let error = $state<string | undefined>();

	async function load(): Promise<void> {
		loading = true;
		error = undefined;
		try {
			[report, keys] = await Promise.all([sshAuthorizedKeysRead(connectionId), sshKeyList().catch(() => [])]);
		} catch (e) {
			error = String(e);
		} finally {
			loading = false;
		}
	}

	onMount(load);

	function mine(entry: AuthorizedKeyEntry): StoredKeyInfo | undefined {
		return entry.fingerprint ? keys.find((k) => k.fingerprint === entry.fingerprint) : undefined;
	}

	async function copy(entry: AuthorizedKeyEntry): Promise<void> {
		if (!entry.key) return;
		await writeText(entry.comment ? `${entry.key} ${entry.comment}` : entry.key);
		addToast(t('sshkeys.public_copied'), 'success');
	}

	let total = $derived(report?.files.reduce((n, f) => n + f.entries.length, 0) ?? 0);
</script>

<Modal open title={t('sshkeys.authorized_title', { host: label })} maxWidth="720px" {onclose}>
	<div class="ak">
		{#if loading}
			<p class="muted">{t('sshkeys.authorized_reading')}</p>
		{:else if error}
			<p class="error" role="alert">{error}</p>
		{:else if report && !report.supported}
			<p class="muted">{t('sshkeys.authorized_unsupported')}</p>
		{:else if report}
			<p class="muted">
				{t('sshkeys.authorized_summary', { user: report.user ?? '?', count: String(total) })}
				{#if report.source === 'default'} {t('sshkeys.authorized_source_default')}{/if}
			</p>
			{#if report.keysCommand}
				<p class="warn">{t('sshkeys.authorized_command', { command: report.keysCommand })}</p>
			{/if}
			{#each report.warnings as w (w)}<p class="warn">{w}</p>{/each}
			{#each report.files as file (file.path)}
				<section class="file">
					<div class="file-head">
						<span class="mono path">{file.path}</span>
						{#if file.mode}<span class="mode mono">{file.mode}</span>{/if}
					</div>
					{#if !file.exists}
						<p class="muted">{t('sshkeys.authorized_missing')}</p>
					{:else if !file.readable}
						<p class="warn">{t('sshkeys.authorized_unreadable')}</p>
					{:else if file.entries.length === 0}
						<p class="muted">{t('sshkeys.authorized_empty')}</p>
					{/if}
					{#each file.warnings as w (w)}<p class="warn">{w}</p>{/each}
					{#each file.entries as entry (entry.line)}
						{@const own = mine(entry)}
						<div class="entry" class:unknown={!own}>
							<div class="entry-main">
								<span class="line mono">{entry.line}</span>
								<span class="algo">{algoLabel(entry)}</span>
								<span class="comment" title={entry.comment ?? ''}>{entry.comment ?? t('sshkeys.no_comment')}</span>
								{#if own}
									<span class="chip own">{own.id === sessionKeyId ? t('sshkeys.match_session', { name: own.name }) : t('sshkeys.match_yours', { name: own.name })}</span>
								{:else}
									<span class="chip">{t('sshkeys.match_unknown')}</span>
								{/if}
								<button class="copy" onclick={() => void copy(entry)} disabled={!entry.key} title={t('common.copy')}>{t('common.copy')}</button>
								<button class="copy" onclick={() => removeEverywhere(entry)} disabled={!entry.key} title={t('sshkeys.remove_menu')}>{t('sshkeys.remove_short')}</button>
							</div>
							<div class="entry-sub mono">{entry.fingerprint ?? ''}</div>
							{#if entry.options}<div class="entry-sub mono opts" title={entry.options}>{entry.options}</div>{/if}
							{#each entry.warnings as w (w)}<div class="entry-warn">{w}</div>{/each}
						</div>
					{/each}
				</section>
			{/each}
		{/if}
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (more = true)}>{t('sshkeys.overview_more')}</Button>
		<Button variant="ghost" onclick={() => void load()} disabled={loading}>{t('sshkeys.authorized_reload')}</Button>
		<Button variant="primary" onclick={onclose}>{t('common.close')}</Button>
	{/snippet}
</Modal>

{#if more}
	<AuthorizedKeysOverview initial={sessionId ? [sessionId] : []} onclose={() => (more = false)} />
{/if}

{#if removing}
	<SshKeyDeploy mode="remove" key={removing.key} foreign={removing.foreign} onclose={() => { removing = null; void load(); }} />
{/if}

<style>
	.ak {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-width: 0;
	}

	.muted,
	.warn,
	.error {
		margin: 0;
		font-size: 0.8125rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.warn {
		color: var(--color-warning, #d97706);
	}

	.error {
		color: var(--color-danger);
	}

	.file {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}

	.file-head {
		display: flex;
		gap: 8px;
		align-items: baseline;
		min-width: 0;
	}

	.path {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mode {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}

	.entry {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		min-width: 0;
	}

	.entry-main {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		flex-wrap: wrap;
	}

	.line {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		min-width: 1.5em;
	}

	.algo {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.comment {
		flex: 1;
		min-width: 0;
		font-size: 0.75rem;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.chip {
		padding: 0 6px;
		border-radius: 8px;
		border: 1px solid var(--color-border);
		font-size: 0.6875rem;
		line-height: 16px;
		color: var(--color-text-secondary);
		white-space: nowrap;
	}

	.chip.own {
		border-color: var(--color-accent);
		color: var(--color-accent);
	}

	.copy {
		border: none;
		background: none;
		color: var(--color-accent);
		font-size: 0.75rem;
		cursor: pointer;
		padding: 0;
	}

	.entry-sub {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.entry-warn {
		font-size: 0.75rem;
		color: var(--color-warning, #d97706);
	}
</style>
