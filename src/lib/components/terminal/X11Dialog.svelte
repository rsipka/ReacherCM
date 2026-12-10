<!--
	X11 forwarding for an SSH tab: whether it works, why not, and a
	read-only check of what the server needs (X11Forwarding, xauth). For a
	tab in tmux, one click brings the new DISPLAY into a pane's shell.
	See src-tauri/src/ssh/x11.rs and x11_check.rs.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { openUrl } from '@tauri-apps/plugin-opener';
	import { t } from '#lib/state/i18n.svelte.js';
	import type { Tab } from '#lib/state/tabs.svelte.js';
	import { sshSend, sshX11ServerCheck, sshX11Status, type X11ServerReport, type X11Status } from '#lib/ipc/ssh.js';
	import { TMUX_DISPLAY_REFRESH, minutesLeft, needsXauth } from '#lib/terminal/x11.js';
	import { isMac } from '#lib/platform.js';
	import { openXRun } from '#lib/state/x11.svelte.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		tab: Tab;
		onclose: () => void;
	}
	let { tab, onclose }: Props = $props();

	const connectionId = $derived(tab.connectionId ?? '');
	const label = $derived(tab.sessionName || tab.title);
	const tmuxTool = $derived(tab.sshConnectParams?.tmux ? (tab.sshConnectParams.tmux.tool ?? 'tmux') : null);
	const mac = isMac();

	let status = $state<X11Status | null>(null);
	let report = $state<X11ServerReport | null>(null);
	let checking = $state(false);
	let checkError = $state<string | null>(null);
	let refreshed = $state(false);

	async function load(): Promise<void> {
		try {
			status = await sshX11Status(connectionId);
		} catch {
			status = null;
		}
	}

	async function check(): Promise<void> {
		checking = true;
		checkError = null;
		try {
			report = await sshX11ServerCheck(connectionId);
		} catch (e) {
			checkError = String(e);
		} finally {
			checking = false;
		}
	}

	onMount(() => {
		void load().then(() => {
			// The server said no: look at once, that is what the dialog is for.
			if (status?.state === 'refused') void check();
		});
	});

	async function refreshDisplay(): Promise<void> {
		await sshSend(connectionId, Array.from(new TextEncoder().encode(`${TMUX_DISPLAY_REFRESH}\r`)));
		refreshed = true;
	}

	let modeText = $derived.by(() => {
		if (!status) return '';
		if (status.trusted) return t('x11.mode_trusted');
		if (status.remainingSecs === null) return t('x11.mode_untrusted_nolimit');
		return t('x11.mode_untrusted_left', { minutes: minutesLeft(status.remainingSecs) });
	});
</script>

<Modal open title={t('x11.title', { host: label })} maxWidth="600px" {onclose}>
	<div class="x11">
		{#if !status}
			<p class="muted">{t('x11.not_asked')}</p>
		{:else}
			{#if status.state === 'on'}
				<p class="ok-text">{t('x11.state_on', { display: status.display ?? '' })}</p>
				<p class="muted">{modeText}</p>
			{:else if status.state === 'waiting'}
				<p class="muted">{t('x11.state_waiting')}</p>
			{:else if status.state === 'expired'}
				<p class="warn">{t('x11.state_expired', { count: status.expiredRefusals })}</p>
				<p class="muted">{t('x11.expired_fix')}</p>
			{:else if status.state === 'refused'}
				<p class="warn">{t('x11.state_refused')}</p>
			{:else if status.state === 'failed'}
				<p class="warn">{t('x11.state_failed', { reason: status.reason ?? '' })}</p>
				{#if needsXauth(status.reason)}<p class="muted">{t('x11.failed_xauth_fix')}</p>{/if}
			{:else}
				<p class="warn">{status.reason ?? t('x11.state_unavailable')}</p>
				{#if mac}
					<div><Button variant="secondary" onclick={() => void openUrl('https://www.xquartz.org')}>{t('x11.get_xquartz')}</Button></div>
				{/if}
			{/if}
			{#if status.lastError && status.state !== 'expired'}
				<p class="muted small">{t('x11.last_error', { error: status.lastError })}</p>
			{/if}

			{#if status.state !== 'unavailable'}
				<h4>{t('x11.server_heading')}</h4>
				{#if checking}
					<p class="muted">{t('x11.checking')}</p>
				{:else if checkError}
					<p class="error" role="alert">{checkError}</p>
				{:else if report && !report.ran}
					<p class="muted">{t('x11.check_no_shell')}</p>
				{:else if report}
					<dl class="facts">
						<dt>xauth</dt>
						<dd>
							{#if report.xauth}
								<span class="ok-text">✓ <span class="mono">{report.xauth}</span></span>
							{:else}
								<span class="warn">{t('x11.xauth_missing')}</span>
								<span class="muted small">{t('x11.xauth_install')}</span>
							{/if}
						</dd>
						<dt>X11Forwarding</dt>
						<dd>
							{#if report.x11Forwarding?.toLowerCase() === 'yes'}
								<span class="ok-text">✓ yes</span>
							{:else}
								<span class="warn">{report.x11Forwarding ?? t('x11.forwarding_unset')}</span>
								<span class="muted small">{t('x11.forwarding_fix')}</span>
							{/if}
						</dd>
						{#if report.x11UseLocalhost}
							<dt>X11UseLocalhost</dt>
							<dd class="mono">{report.x11UseLocalhost}</dd>
						{/if}
					</dl>
					{#if report.matchBlocks}<p class="muted small">{t('x11.match_note')}</p>{/if}
					{#if report.unreadable.length}<p class="muted small">{t('x11.unreadable_note', { files: report.unreadable.join(', ') })}</p>{/if}
					{#if !report.fromSshdT}<p class="muted small">{t('x11.files_note')}</p>{/if}
					{#if report.xauth && report.x11Forwarding?.toLowerCase() === 'yes' && status.state === 'refused'}
						<p class="muted small">{t('x11.all_fine_refused')}</p>
					{/if}
				{:else}
					<p class="muted">{t('x11.check_hint')}</p>
				{/if}
			{/if}

			{#if tmuxTool === 'tmux' || tmuxTool === 'byobu'}
				<h4>{t('x11.tmux_heading')}</h4>
				<p class="muted">{t('x11.tmux_hint')}</p>
				<code class="mono cmd">{TMUX_DISPLAY_REFRESH}</code>
				{#if refreshed}<p class="ok-text small">{t('x11.tmux_sent')}</p>{/if}
			{/if}
		{/if}
	</div>
	{#snippet actions()}
		{#if status && (tmuxTool === 'tmux' || tmuxTool === 'byobu') && tab.link !== 'down'}
			<Button variant="secondary" onclick={() => void refreshDisplay()}>{t('x11.tmux_refresh')}</Button>
		{/if}
		{#if status && (status.state === 'on' || status.state === 'waiting') && tab.link !== 'down'}
			<Button variant="secondary" onclick={() => { onclose(); openXRun(tab.id); }}>{t('xrun.menu')}</Button>
		{/if}
		{#if status && status.state !== 'unavailable'}
			<Button variant="secondary" disabled={checking || tab.link === 'down'} onclick={() => void check()}>{report ? t('x11.check_again') : t('x11.check')}</Button>
		{/if}
		<Button variant="primary" onclick={onclose}>{t('common.close')}</Button>
	{/snippet}
</Modal>

<style>
	.x11 {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
	}

	h4 {
		margin: 8px 0 0;
		font-size: 0.75rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--color-text-secondary);
	}

	.muted,
	.warn,
	.error,
	.ok-text {
		margin: 0;
		font-size: 0.8125rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.warn {
		color: var(--color-warning);
	}

	.error {
		color: var(--color-danger);
	}

	.ok-text {
		color: var(--color-success);
	}

	.small {
		font-size: 0.75rem;
	}

	.mono {
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
	}

	.cmd {
		display: block;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		overflow-x: auto;
		white-space: nowrap;
		user-select: text;
	}

	.facts {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: 6px 12px;
		margin: 0;
		font-size: 0.8125rem;
	}

	.facts dt {
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.facts dd {
		margin: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
	}
</style>
