<script lang="ts">
	import { onDestroy, onMount, tick } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { FitAddon } from '@xterm/addon-fit';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import { agents as listAgents, hostPort, savedLogin, SshError, WebTelnet, type Agent, type Login, type WebSftp } from './lib/ssh';
	import { Cancelled, Chain, open as openRoute, plan as planRoute, type Found, type Hop, type Lookup, type Plan } from './lib/route';
	import FilesView from './FilesView.svelte';

	interface Props {
		found: Found;
		lookup: Lookup;
		/** The tab is showing. */
		active: boolean;
		onclose: () => void;
	}
	let { found, lookup, active, onclose }: Props = $props();

	type Step = 'agents' | 'connecting' | 'hostkey' | 'login' | 'terminal' | 'closed' | 'error';
	let step = $state<Step>('connecting');
	let message = $state('');
	let progress = $state('');
	let agentList = $state<Agent[]>([]);
	let agentName = $state('');
	let hops = $state<string[]>([]);
	let promptHop = $state<Hop | null>(null);
	let hostKey = $state<{ algorithm: string; fingerprint: string } | null>(null);
	let hostCheck = $state<'new' | 'changed'>('new');
	let login = $state<Login>({ username: '' });
	let loginError = $state('');
	let showFiles = $state(false);
	let sftp = $state<WebSftp | null>(null);
	let filesError = $state('');
	let termEl: HTMLDivElement | undefined = $state();

	let answer: ((value: any) => void) | null = null;
	let chain: Chain | null = null;
	let telnet: WebTelnet | null = null;
	let term: Terminal | null = null;
	let fit: FitAddon | null = null;
	let observer: ResizeObserver | null = null;
	let routePlan: Plan | null = null;
	let gone = false;

	const session = $derived(found.raw);
	const kind: string = $derived(session.kind ?? 'ssh');
	const port: number = $derived(Number(session.port) || (kind === 'telnet' ? 23 : 22));
	const target = $derived(hostPort(session.host ?? '', port));

	function fail(e: unknown) {
		if (e instanceof Cancelled) {
			onclose();
			return;
		}
		message = e instanceof SshError ? t(e.key, e.params) : t('web.ssh_error_connect', { reason: String(e) });
		step = 'error';
	}

	onMount(async () => {
		if (kind !== 'ssh' && kind !== 'telnet') {
			message = t('web.ssh_only_ssh');
			step = 'error';
			return;
		}
		try {
			routePlan = planRoute(found, lookup);
			hops = routePlan.hops.map((h) => h.label);
			if (routePlan.agent) {
				agentName = routePlan.agent.name;
				await connect(routePlan.agent.id);
				return;
			}
			agentList = await listAgents();
			step = 'agents';
		} catch (e) {
			fail(e);
		}
	});

	$effect(() => {
		if (active && step === 'terminal') void tick().then(() => term?.focus());
	});

	function ask<T>(next: Step): Promise<T> {
		step = next;
		return new Promise<T>((resolve) => (answer = resolve));
	}

	function reply(value: unknown) {
		const done = answer;
		answer = null;
		step = 'connecting';
		done?.(value);
	}

	async function connect(agent: string) {
		if (!routePlan) return;
		step = 'connecting';
		const targetHop: Hop | null =
			kind === 'ssh'
				? { label: session.name || target, host: session.host, port, login: savedLogin(session, found.credentials), session }
				: null;
		try {
			const opened = await openRoute(
				routePlan,
				agent,
				targetHop,
				{
					progress: (label) => (progress = label),
					hostKey: (hop, key, check) => {
						promptHop = hop;
						hostKey = key;
						hostCheck = check;
						return ask<boolean>('hostkey');
					},
					login: (hop, current, failed) => {
						promptHop = hop;
						login = { ...current };
						loginError = failed;
						return ask<Login | null>('login');
					}
				},
				{ unreadable: t('web.ssh_key_unreadable'), failed: t('web.ssh_auth_failed') }
			);
			chain = opened.chain;
			if (gone) {
				// The tab was closed while connecting.
				opened.tcp?.free();
				await chain.close();
				return;
			}
			if (kind === 'ssh' && targetHop) login = { username: targetHop.login.username };
			await startTerminal(opened.tcp);
		} catch (e) {
			fail(e);
		}
	}

	async function pickAgent(agent: Agent) {
		agentName = agent.name;
		await connect(agent.id);
	}

	function submitLogin(event: SubmitEvent) {
		event.preventDefault();
		reply({ ...login });
	}

	async function startTerminal(tcp: import('./lib/ssh').WebTcp | null) {
		step = 'terminal';
		await tick();
		term = new Terminal({ cursorBlink: true, fontFamily: 'ui-monospace, Menlo, Consolas, monospace', fontSize: 14 });
		fit = new FitAddon();
		term.loadAddon(fit);
		term.open(termEl!);
		fit.fit();
		const encoder = new TextEncoder();
		const onData = (data: Uint8Array) => term?.write(data);
		const onClose = (status: unknown) => {
			if (kind === 'telnet') {
				message = typeof status === 'string' ? t('web.ssh_error_connect', { reason: status }) : t('web.ssh_closed');
			} else {
				message = status === null || status === undefined ? t('web.ssh_closed') : t('web.ssh_closed_status', { status: String(status) });
			}
			step = 'closed';
			term?.blur();
		};
		observer = new ResizeObserver(() => {
			// A hidden tab has no size; fit when it shows again.
			if (termEl && termEl.clientWidth > 0) fit?.fit();
		});
		observer.observe(termEl!);
		if (kind === 'telnet' && tcp) {
			const saved = savedLogin(session, found.credentials);
			login = { username: saved.username };
			telnet = WebTelnet.start(
				tcp,
				session.telnet ? JSON.stringify(session.telnet) : '',
				term.cols,
				term.rows,
				saved.username || undefined,
				saved.password || undefined,
				onData,
				onClose
			);
			term.onData((data) => void telnet?.write(encoder.encode(data)).catch(() => undefined));
			term.onResize(({ cols, rows }) => void telnet?.resize(cols, rows));
		} else {
			const ssh = chain?.last;
			if (!ssh) return;
			term.onData((data) => void ssh.write(encoder.encode(data)).catch(() => undefined));
			term.onResize(({ cols, rows }) => void ssh.resize(cols, rows));
			await ssh.openShell('xterm-256color', term.cols, term.rows, onData, onClose);
		}
		if (active) term.focus();
	}

	async function toggleFiles() {
		showFiles = !showFiles;
		if (showFiles && !sftp && chain?.last) {
			filesError = '';
			try {
				sftp = await chain.last.openSftp();
			} catch (e) {
				const reason = e instanceof Error ? e.message : String(e);
				filesError = reason === 'sftp_unavailable' ? t('web.files_unavailable') : t('web.files_error', { reason });
			}
		}
	}

	async function shutdown() {
		gone = true;
		if (answer) {
			const done = answer;
			answer = null;
			done(step === 'hostkey' ? false : null);
		}
		await sftp?.close().catch(() => undefined);
		sftp?.free();
		sftp = null;
		await telnet?.close().catch(() => undefined);
		telnet?.free();
		telnet = null;
		await chain?.close();
		chain = null;
	}

	async function disconnect() {
		await shutdown();
		onclose();
	}

	onDestroy(() => {
		observer?.disconnect();
		term?.dispose();
		void shutdown();
	});
</script>

<section class="session">
	<header>
		<strong>{session.name}</strong>
		<span class="muted mono">{login.username ? `${login.username}@` : ''}{target}</span>
		{#if agentName || hops.length}
			<span class="muted">· {t('web.ssh_via', { agent: [agentName, ...hops].filter(Boolean).join(' → ') })}</span>
		{/if}
		<span class="spacer"></span>
		{#if kind === 'ssh' && (step === 'terminal' || step === 'closed')}
			<button class:on={showFiles} onclick={toggleFiles} aria-pressed={showFiles}>{t('web.files')}</button>
		{/if}
		{#if step === 'terminal'}<button onclick={disconnect}>{t('web.disconnect')}</button>{/if}
	</header>

	{#if step === 'agents'}
		<div class="card">
			{#if agentList.length === 0}
				<p>{t('web.ssh_no_agents')}</p>
				<button onclick={onclose}>{t('web.close_tab')}</button>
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
		<p class="muted">{progress ? t('web.route_connecting', { host: progress }) : t('web.ssh_connecting')}</p>
	{:else if step === 'hostkey' && hostKey && promptHop}
		{@const where = hostPort(promptHop.host, promptHop.port)}
		<div class="card">
			{#if hostCheck === 'new'}
				<h2>{t('web.ssh_hostkey_new_title')}</h2>
				<p>{t('web.ssh_hostkey_new', { host: where })}</p>
				<p class="mono">{hostKey.algorithm} {hostKey.fingerprint}</p>
				<div class="row">
					<button class="primary" onclick={() => reply(true)}>{t('web.ssh_hostkey_trust')}</button>
					<button onclick={() => reply(false)}>{t('web.cancel')}</button>
				</div>
			{:else}
				<h2 class="error">{t('web.ssh_hostkey_changed_title')}</h2>
				<p>{t('web.ssh_hostkey_changed', { host: where })}</p>
				<p class="mono">{hostKey.algorithm} {hostKey.fingerprint}</p>
				<button onclick={() => reply(false)}>{t('web.close_tab')}</button>
			{/if}
		</div>
	{:else if step === 'login' && promptHop}
		<form class="card" onsubmit={submitLogin}>
			<h2>{t('web.ssh_login_title', { host: promptHop.label })}</h2>
			<input placeholder={t('web.ssh_username')} aria-label={t('web.ssh_username')} autocomplete="username" bind:value={login.username} />
			{#if login.key}
				<input type="password" placeholder={t('web.ssh_key_passphrase')} aria-label={t('web.ssh_key_passphrase')} bind:value={login.passphrase} />
			{:else}
				<input type="password" placeholder={t('web.ssh_password')} aria-label={t('web.ssh_password')} autocomplete="current-password" bind:value={login.password} />
			{/if}
			{#if loginError}<p class="error">{loginError}</p>{/if}
			<div class="row">
				<button class="primary" type="submit" disabled={!login.username}>{t('web.ssh_login')}</button>
				<button type="button" onclick={() => reply(null)}>{t('web.cancel')}</button>
			</div>
		</form>
	{:else if step === 'error'}
		<div class="card">
			<p class="error">{message}</p>
			<button onclick={onclose}>{t('web.close_tab')}</button>
		</div>
	{/if}
	{#if step === 'terminal' || step === 'closed'}
		<div class="panes">
			<div class="term" bind:this={termEl}></div>
			{#if showFiles}
				<div class="files">
					{#if sftp}
						<FilesView {sftp} />
					{:else if filesError}
						<p class="error">{filesError}</p>
					{:else}
						<p class="muted">{t('web.loading')}</p>
					{/if}
				</div>
			{/if}
		</div>
		{#if step === 'closed'}
			<p class="muted closed">{message} <button onclick={onclose}>{t('web.close_tab')}</button></p>
		{/if}
	{/if}
</section>

<style>
	.session {
		display: flex;
		flex-direction: column;
		height: calc(100vh - 140px);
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
	.panes {
		flex: 1;
		display: flex;
		gap: 10px;
		min-height: 200px;
	}
	.term {
		flex: 1;
		min-width: 0;
		background: #000;
		border-radius: 8px;
		padding: 6px;
	}
	.files {
		flex: 0 0 42%;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	button.on {
		border-color: var(--accent, #4c8bf5);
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
	@media (max-width: 800px) {
		.panes {
			flex-direction: column;
		}
		.files {
			flex: 1 1 50%;
		}
	}
</style>
