<!--
	Which engine runs Ansible, with every option's status beside it.

	Native, WSL, container and each open SSH connection are rows in one
	select. A row that cannot run says why in the chip next to it, so nobody
	has to know that Windows cannot be a control node — the picker knows.
	Choosing a remote host checks it once and remembers. When nothing here
	can run, the first open SSH session is picked; when there is none, the
	chip says what to open.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getEngines,
		loadEngines,
		getRemoteEngine,
		checkRemoteEngine
	} from '#lib/state/ansible.svelte.js';
	import type { AnsibleExecutionTarget } from '#lib/ipc/ansible.js';
	import { sshListConnections, type ConnectionInfo } from '#lib/ipc/ssh.js';
	import { faGear } from '@fortawesome/free-solid-svg-icons';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import RunServerDialog from '#lib/components/devops/RunServerDialog.svelte';
	import { devopsServerCheck, type RunServer, type ServerTools } from '#lib/ipc/devops-server.js';
	import { sessionList } from '#lib/ipc/sessions.js';
	import { isMobile } from '#lib/platform.js';

	interface Props {
		onchange: (target: AnsibleExecutionTarget | null) => void;
		/** The project, for its server (Server in the menu). */
		projectId: string;
		runServer: RunServer | null;
		onsaveServer: (server: RunServer | null) => Promise<void>;
	}
	let { onchange, projectId, runServer, onsaveServer }: Props = $props();

	/** A phone or tablet: nothing runs here, only on a server. */
	const mobile = isMobile();
	let serverDialog = $state(false);
	let serverName = $state<string | null>(null);
	let serverCheck = $state<ServerTools | null>(null);
	let serverError = $state<string | null>(null);
	let serverChecking = $state(false);

	async function nameServer() {
		const id = runServer?.sessionId;
		if (!id) {
			serverName = null;
			return;
		}
		try {
			serverName = (await sessionList()).find((s) => s.id === id)?.name ?? t('devops.server_unknown');
		} catch {
			serverName = t('devops.server_unknown');
		}
	}

	async function checkServer() {
		if (!runServer?.sessionId) return;
		serverChecking = true;
		serverCheck = null;
		serverError = null;
		try {
			serverCheck = await devopsServerCheck('ansible', runServer.sessionId);
		} catch (e) {
			serverError = String(e);
		} finally {
			serverChecking = false;
		}
	}

	async function saveServer(server: RunServer | null) {
		await onsaveServer(server);
		await nameServer();
		if (server) {
			choice = 'server';
			onchange(toTarget(choice));
			await checkServer();
		} else if (choice === 'server') {
			choice = mobile ? '' : (engines.find((e) => e.available)?.kind ?? '');
			onchange(choice ? toTarget(choice) : null);
		}
	}

	let engines = $derived(getEngines());
	let connections = $state<ConnectionInfo[]>([]);
	let choice = $state('');

	async function refreshConnections() {
		try {
			connections = await sshListConnections();
		} catch {
			connections = [];
		}
	}

	onMount(async () => {
		await nameServer();
		// A project with a server runs there; on a phone, only there.
		if (runServer || mobile) {
			choice = runServer ? 'server' : '';
			onchange(choice ? toTarget(choice) : null);
			if (runServer) await checkServer();
			if (mobile) return;
		}
		await loadEngines();
		await refreshConnections();
		if (choice) return;
		// Pick the first engine that works, in the order they were offered;
		// failing that, the first open SSH session.
		const first = engines.find((e) => e.available);
		if (first) {
			choice = first.kind;
		} else if (connections.length > 0) {
			choice = `ssh:${connections[0].id}`;
			await checkRemoteEngine(connections[0].id);
		}
		onchange(choice ? toTarget(choice) : null);
	});

	let nothingRuns = $derived(!runServer && !engines.some((e) => e.available) && connections.length === 0);

	function toTarget(c: string): AnsibleExecutionTarget {
		if (c === 'native') return { type: 'local' };
		if (c === 'wsl') return { type: 'wsl' };
		if (c === 'container') return { type: 'container' };
		if (c.startsWith('ssh:')) return { type: 'ssh', connectionId: c.slice(4) };
		if (c === 'server') return { type: 'server' };
		return { type: 'local' };
	}

	async function onSelect(e: Event) {
		const value = (e.currentTarget as HTMLSelectElement).value;
		if (value === 'server' && !runServer) {
			// Nothing chosen yet: ask, and stay where it was until saved.
			(e.currentTarget as HTMLSelectElement).value = choice;
			serverDialog = true;
			return;
		}
		choice = value;
		if (choice === 'server') void checkServer();
		if (choice.startsWith('ssh:')) await checkRemoteEngine(choice.slice(4));
		onchange(toTarget(choice));
	}

	let current = $derived.by(() => {
		if (choice.startsWith('ssh:')) return getRemoteEngine(choice.slice(4));
		return engines.find((e) => e.kind === choice) ?? null;
	});

	function engineLabel(kind: string): string {
		if (kind === 'native') return t('ansible.engine_native');
		if (kind === 'wsl') return t('ansible.engine_wsl');
		if (kind === 'container') return t('ansible.engine_container');
		return t('ansible.engine_remote');
	}
</script>

<div class="picker">
	<select class="target-select" value={choice} onchange={onSelect} onfocus={refreshConnections}>
		{#if !choice}
			<option value="" disabled>{t('ansible.engine_choose')}</option>
		{/if}
		{#if !mobile}
			{#each engines as e (e.kind)}
				<option value={e.kind} disabled={!e.available}>
					{engineLabel(e.kind)}{e.detail && e.kind === 'wsl' ? ` · ${e.detail}` : ''}{e.detail && e.kind === 'container' ? ` · ${e.detail.split(' · ')[0]}` : ''}{e.available ? '' : ` — ${t('ansible.engine_unavailable')}`}
				</option>
			{/each}
		{/if}
		<option value="server">{serverName ? t('devops.server_option', { name: serverName }) : t('devops.server_option_choose')}</option>
		{#if !mobile}
			{#each connections as c (c.id)}
				<option value={`ssh:${c.id}`}>{t('ansible.engine_remote')} · {c.username}@{c.host}</option>
			{/each}
		{/if}
	</select>
	{#if choice === 'server' || (mobile && !runServer)}
		<button class="server-gear" onclick={() => (serverDialog = true)} title={t('devops.server_title')} aria-label={t('devops.server_title')}>
			<FaIcon icon={faGear} />
		</button>
	{/if}

	{#if choice === 'server'}
		{@const hit = serverCheck?.found.find((f) => f.program === 'ansible-playbook')}
		{#if serverChecking}
			<span class="chip"><span class="spinner"></span>{t('ansible.engine_checking')}</span>
		{:else if serverError}
			<span class="chip bad" title={serverError}><span class="dot"></span><span>{serverError}</span></span>
		{:else if serverCheck}
			<span class="chip" class:ok={!!hit} class:bad={!hit} title={hit ? '' : t('devops.server_install_ansible')}>
				<span class="dot"></span>
				<span class="mono">{hit ? hit.version : t('devops.server_no_ansible')}</span>
			</span>
		{/if}
	{:else if mobile && !runServer}
		<span class="chip bad hint"><span class="dot"></span><span>{t('devops.server_mobile_hint')}</span></span>
	{:else if current}
		<span class="chip" class:ok={current.available} class:bad={!current.available} title={current.reason ?? current.detail ?? ''}>
			<span class="dot"></span>
			{#if current.available}
				<span class="mono">{current.version ?? '—'}</span>
				{#if current.unofficial}<span class="dim">· {t('ansible.engine_unofficial')}</span>{/if}
				{#if current.kind === 'container' && current.detail}<span class="dim">· {current.detail.split(' · ')[1] ?? ''}</span>{/if}
			{:else}
				<span>{current.reason ?? t('ansible.engine_unavailable')}</span>
			{/if}
		</span>
	{:else if choice.startsWith('ssh:')}
		<span class="chip"><span class="spinner"></span>{t('ansible.engine_checking')}</span>
	{:else if nothingRuns}
		<span class="chip bad hint"><span class="dot"></span><span>{t('ansible.engine_none_hint')}</span></span>
	{/if}
</div>

<RunServerDialog open={serverDialog} tool="ansible" {projectId} server={runServer} onclose={() => (serverDialog = false)} onsave={saveServer} />

<style>
	.server-gear {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		padding: 0;
		background: none;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.server-gear:hover {
		color: var(--color-text-primary);
	}

	.picker {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		flex-wrap: wrap;
	}

	.target-select {
		padding: 5px 10px;
		font-size: 0.8125rem;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		font-family: inherit;
		max-width: 320px;
	}

	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 3px 9px;
		border: 1px solid var(--color-border);
		border-radius: 10px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		max-width: 480px;
		min-width: 0;
	}

	.chip span:not(.dot):not(.spinner) {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	/* The hint is a sentence, not a status: let it wrap. */
	.chip.hint {
		max-width: none;
		flex: 1 1 260px;
	}

	.chip.hint span:not(.dot) {
		white-space: normal;
		line-height: 1.4;
	}

	.dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		flex-shrink: 0;
		background: var(--color-text-tertiary);
	}

	.chip.ok .dot {
		background: var(--color-success, #10b981);
	}

	.chip.bad .dot {
		background: var(--color-warning, #f59e0b);
	}

	.chip.bad {
		border-color: color-mix(in srgb, var(--color-warning, #f59e0b) 45%, var(--color-border));
	}

	.mono {
		font-family: var(--font-mono, monospace);
		color: var(--color-text-primary);
	}

	.dim {
		color: var(--color-text-tertiary);
	}

	.spinner {
		width: 10px;
		height: 10px;
		border: 2px solid color-mix(in srgb, var(--color-accent) 30%, transparent);
		border-top-color: var(--color-accent);
		border-radius: 50%;
		animation: spin 0.8s linear infinite;
	}

	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}
</style>
