<script lang="ts">
	import { onDestroy, onMount, tick } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { FitAddon } from '@xterm/addon-fit';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import {
		agents as listAgents,
		checkHostKey,
		connect,
		hostPort,
		routeAgent,
		savedLogin,
		SshError,
		trustHostKey,
		type Agent,
		type Login,
		type WebSsh
	} from './lib/ssh';

	interface Props {
		session: Record<string, any>;
		credentials: Map<string, Record<string, any>>;
		onclose: () => void;
	}
	let { session, credentials, onclose }: Props = $props();

	type Step = 'agents' | 'connecting' | 'hostkey' | 'login' | 'terminal' | 'closed' | 'error';
	let step = $state<Step>('connecting');
	let message = $state('');
	let agentList = $state<Agent[]>([]);
	let agentName = $state('');
	let hostKey = $state<{ algorithm: string; fingerprint: string } | null>(null);
	let hostCheck = $state<'new' | 'changed'>('new');
	let login = $state<Login>({ username: '' });
	let loginError = $state('');
	let busy = $state(false);
	let termEl: HTMLDivElement | undefined = $state();

	let ssh: WebSsh | null = null;
	let term: Terminal | null = null;
	let fit: FitAddon | null = null;
	let observer: ResizeObserver | null = null;
	let tried = false;

	const host: string = $derived(session.host ?? '');
	const port: number = $derived(session.port || 22);
	const target = $derived(hostPort(host, port));

	function fail(e: unknown) {
		message = e instanceof SshError ? t(e.key, e.params) : t('web.ssh_error_connect', { reason: String(e) });
		step = 'error';
	}

	onMount(async () => {
		if ((session.kind ?? 'ssh') !== 'ssh') {
			message = t('web.ssh_only_ssh');
			step = 'error';
			return;
		}
		try {
			const fromRoute = routeAgent(session);
			if (fromRoute) {
				agentName = fromRoute.name;
				await open(fromRoute.agent);
				return;
			}
			agentList = await listAgents();
			step = 'agents';
		} catch (e) {
			fail(e);
		}
	});

	async function open(agent: string) {
		step = 'connecting';
		try {
			ssh = await connect(agent, host, port);
			hostKey = ssh.hostKey();
			if (!hostKey) throw new SshError('web.ssh_error_connect', { reason: 'no host key' });
			const check = await checkHostKey(session, target, hostKey);
			if (check === 'known') return startLogin();
			hostCheck = check;
			step = 'hostkey';
		} catch (e) {
			fail(e);
		}
	}

	async function pickAgent(agent: Agent) {
		agentName = agent.name;
		await open(agent.id);
	}

	async function trust() {
		if (!hostKey) return;
		await trustHostKey(target, hostKey.fingerprint);
		await startLogin();
	}

	async function startLogin() {
		login = savedLogin(session, credentials);
		if (login.username && (login.password || login.key) && !tried) {
			tried = true;
			if (await tryLogin()) return;
		}
		step = 'login';
	}

	async function tryLogin(): Promise<boolean> {
		if (!ssh) return false;
		busy = true;
		loginError = '';
		try {
			const ok = login.key
				? await ssh.authKey(login.username, login.key, login.passphrase)
				: await ssh.authPassword(login.username, login.password ?? '');
			if (ok) {
				await startShell();
				return true;
			}
			loginError = t('web.ssh_auth_failed');
		} catch (e) {
			const text = e instanceof Error ? e.message : String(e);
			if (text === 'key_unreadable') loginError = t('web.ssh_key_unreadable');
			else {
				fail(e);
				return true;
			}
		} finally {
			busy = false;
		}
		return false;
	}

	async function submitLogin(event: SubmitEvent) {
		event.preventDefault();
		await tryLogin();
	}

	async function startShell() {
		if (!ssh) return;
		step = 'terminal';
		await tick();
		term = new Terminal({ cursorBlink: true, fontFamily: 'ui-monospace, Menlo, Consolas, monospace', fontSize: 14 });
		fit = new FitAddon();
		term.loadAddon(fit);
		term.open(termEl!);
		fit.fit();
		const encoder = new TextEncoder();
		term.onData((data) => void ssh?.write(encoder.encode(data)).catch(() => undefined));
		term.onResize(({ cols, rows }) => void ssh?.resize(cols, rows));
		observer = new ResizeObserver(() => fit?.fit());
		observer.observe(termEl!);
		await ssh.openShell('xterm-256color', term.cols, term.rows, (data: Uint8Array) => term?.write(data), (status: number | null) => {
			message = status === null || status === undefined ? t('web.ssh_closed') : t('web.ssh_closed_status', { status: String(status) });
			step = 'closed';
			term?.blur();
		});
		term.focus();
	}

	async function disconnect() {
		await ssh?.close().catch(() => undefined);
		onclose();
	}

	onDestroy(() => {
		observer?.disconnect();
		term?.dispose();
		void ssh?.close().catch(() => undefined);
		ssh?.free();
		ssh = null;
	});
</script>

<section class="ssh">
	<header>
		<button onclick={disconnect}>{t('web.back')}</button>
		<strong>{session.name}</strong>
		<span class="muted mono">{login.username ? `${login.username}@` : ''}{target}</span>
		{#if agentName}<span class="muted">· {t('web.ssh_via', { agent: agentName })}</span>{/if}
		<span class="spacer"></span>
		{#if step === 'terminal'}<button onclick={disconnect}>{t('web.disconnect')}</button>{/if}
	</header>

	{#if step === 'agents'}
		<div class="card">
			{#if agentList.length === 0}
				<p>{t('web.ssh_no_agents')}</p>
			{:else}
				<p>{t('web.ssh_pick_agent')}</p>
				{#each agentList as agent (agent.id)}
					<button class="agent" onclick={() => pickAgent(agent)} disabled={!agent.online}>
						<span>{agent.name}</span>
						<span class="muted">{agent.organization_name}{agent.online ? '' : ` · ${t('web.ssh_agent_offline')}`}</span>
					</button>
				{/each}
			{/if}
		</div>
	{:else if step === 'connecting'}
		<p class="muted">{t('web.ssh_connecting')}</p>
	{:else if step === 'hostkey' && hostKey}
		<div class="card">
			{#if hostCheck === 'new'}
				<h2>{t('web.ssh_hostkey_new_title')}</h2>
				<p>{t('web.ssh_hostkey_new', { host: target })}</p>
				<p class="mono">{hostKey.algorithm} {hostKey.fingerprint}</p>
				<div class="row">
					<button class="primary" onclick={trust}>{t('web.ssh_hostkey_trust')}</button>
					<button onclick={disconnect}>{t('web.cancel')}</button>
				</div>
			{:else}
				<h2 class="error">{t('web.ssh_hostkey_changed_title')}</h2>
				<p>{t('web.ssh_hostkey_changed', { host: target })}</p>
				<p class="mono">{hostKey.algorithm} {hostKey.fingerprint}</p>
				<button onclick={disconnect}>{t('web.back')}</button>
			{/if}
		</div>
	{:else if step === 'login'}
		<form class="card" onsubmit={submitLogin}>
			<h2>{t('web.ssh_login_title', { host: target })}</h2>
			<input placeholder={t('web.ssh_username')} aria-label={t('web.ssh_username')} autocomplete="username" bind:value={login.username} />
			{#if login.key}
				<input type="password" placeholder={t('web.ssh_key_passphrase')} aria-label={t('web.ssh_key_passphrase')} bind:value={login.passphrase} />
			{:else}
				<input type="password" placeholder={t('web.ssh_password')} aria-label={t('web.ssh_password')} autocomplete="current-password" bind:value={login.password} />
			{/if}
			{#if loginError}<p class="error">{loginError}</p>{/if}
			<button class="primary" type="submit" disabled={busy || !login.username}>{t('web.ssh_login')}</button>
		</form>
	{:else if step === 'error'}
		<div class="card">
			<p class="error">{message}</p>
			<button onclick={onclose}>{t('web.back')}</button>
		</div>
	{/if}
	{#if step === 'terminal' || step === 'closed'}
		<div class="term" bind:this={termEl}></div>
		{#if step === 'closed'}
			<p class="muted closed">{message} <button onclick={onclose}>{t('web.back')}</button></p>
		{/if}
	{/if}
</section>

<style>
	.ssh {
		display: flex;
		flex-direction: column;
		height: calc(100vh - 100px);
		gap: 10px;
	}
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
	}
	.spacer {
		flex: 1;
	}
	.card {
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 20px;
		display: flex;
		flex-direction: column;
		gap: 12px;
		align-items: flex-start;
		max-width: 560px;
	}
	.card p,
	.card h2 {
		margin: 0;
	}
	.row {
		display: flex;
		gap: 10px;
	}
	.agent {
		display: flex;
		justify-content: space-between;
		width: 100%;
		gap: 16px;
	}
	.term {
		flex: 1;
		min-height: 200px;
		background: #000;
		border-radius: 8px;
		padding: 6px;
	}
	.mono {
		font-family: ui-monospace, monospace;
		word-break: break-all;
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
	}
	.closed {
		margin: 0;
	}
</style>
