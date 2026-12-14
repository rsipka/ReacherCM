<script lang="ts">
	import { onDestroy, onMount, tick } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { FitAddon } from '@xterm/addon-fit';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import { agents as listAgents, checkHostKey, connectTcp, hostPort, savedLogin, SshError, trustHostKey, wasmError, WebTcp, WebTelnet, type Agent, type Login, type RdpStart, type WebSftp } from './lib/ssh';
	import { Cancelled, Chain, open as openRoute, plan as planRoute, type Found, type Hop, type Lookup, type Plan } from './lib/route';
	import FilesView from './FilesView.svelte';
	import DesktopView from './DesktopView.svelte';
	import { beginRdp, DesktopLoginError, fixedSize, startRdp, startVnc, type Remote, type Screen } from './lib/remote';
	import { keysymForEvent } from '#lib/vnc/keysym.js';
	import { prefs, terminalOptions } from './lib/prefs.svelte';
	import KeyBar from './KeyBar.svelte';
	import SnippetsMenu from './SnippetsMenu.svelte';
	import { withModifiers, type Held } from './lib/keybar';
	import type { Snippet } from './lib/vault';
	import HttpsPanel from './HttpsPanel.svelte';
	import { proxmoxFor, type HttpsSession } from './lib/https';
	import { proxmoxError } from '#lib/components/proxmox/proxmox-format.js';
	import type { ProxmoxConsole } from '#lib/ipc/proxmox.js';

	interface Props {
		found: Found;
		lookup: Lookup;
		/** The tab is showing. */
		active: boolean;
		/** The person's snippets. */
		snippets?: Snippet[];
		/** A Proxmox console of `found` (a Proxmox session whose tab is open). */
		consoleOf?: { kind: 'vnc' | 'term'; target: ProxmoxConsole } | null;
		/** Typed once the SSH shell is quiet after logging in (a BMC's serial console command). */
		afterLogin?: string;
		onclose: () => void;
	}
	let { found, lookup, active, snippets = [], consoleOf = null, afterLogin = '', onclose }: Props = $props();

	type Step = 'agents' | 'connecting' | 'hostkey' | 'login' | 'terminal' | 'closed' | 'desktop' | 'https' | 'error';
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
	/** A remote desktop's connection, handed to DesktopView. */
	let desktopTcp: import('./lib/ssh').WebTcp | null = null;
	/** RDP: negotiated and encrypted, its certificate accepted; not logged in yet. */
	let rdpStart: RdpStart | null = null;
	let rdpPassword = '';
	let root: HTMLElement | undefined = $state();
	let desktopKey = $state(0);
	let desktopEnded = $state('');
	/** The login a remote desktop asked for again (wrong or missing password). */
	let desktopLogin: Login | null = null;
	let lastAgent = '';

	let answer: ((value: any) => void) | null = null;
	let chain: Chain | null = null;
	let telnet: WebTelnet | null = null;
	let term: Terminal | null = null;
	const PHONE = matchMedia('(pointer: coarse)').matches;
	/** Ctrl/Alt held from the key row for the next key. */
	let held = $state<Held>({ ctrl: false, alt: false });
	let showSnippets = $state(false);
	let showKeys = $state(true);
	const keyRow = $derived(prefs.barShow === 'always' || (PHONE && prefs.barShow !== 'never'));
	/** The synced preferences, with the session's own cursor on top. */
	function sessionTerminalOptions() {
		const options = terminalOptions(PHONE);
		const style = found.raw.cursor_style;
		if (style === 'block' || style === 'underline' || style === 'bar') options.cursorStyle = style;
		if (typeof found.raw.cursor_blink === 'boolean') options.cursorBlink = found.raw.cursor_blink;
		return options;
	}
	// The synced terminal preferences, followed live (also a change made in
	// the page's Preferences while this terminal is open).
	$effect(() => {
		const options = sessionTerminalOptions();
		if (!term) return;
		term.options = options;
		fit?.fit();
	});
	let fit: FitAddon | null = null;
	let observer: ResizeObserver | null = null;
	let routePlan: Plan | null = null;
	let gone = false;

	const session = $derived(found.raw);
	/** A Proxmox console runs as VNC or a terminal (termproxy, by the Telnet code). */
	const kind: string = $derived(consoleOf ? (consoleOf.kind === 'term' ? 'telnet' : 'vnc') : (session.kind ?? 'ssh'));
	const DESKTOPS = new Set(['vnc', 'rdp']);
	const desktop = $derived(DESKTOPS.has(kind));
	/** Sessions over HTTPS: the app's own pages for them (HttpsPanel). */
	const HTTPS = new Set(['proxmox', 'bmc']);
	let httpsSession = $state<HttpsSession | null>(null);
	/** A Proxmox console's VNC password (from its ticket). */
	let consolePassword = '';
	const DEFAULT_PORT: Record<string, number> = { telnet: 23, vnc: 5900, rdp: 3389, proxmox: 8006, bmc: 443 };
	const port: number = $derived(Number(session.port) || DEFAULT_PORT[kind] || 22);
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
		if (consoleOf) {
			await startConsole();
			return;
		}
		if (kind !== 'ssh' && kind !== 'telnet' && !DESKTOPS.has(kind) && !HTTPS.has(kind)) {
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
		lastAgent = agent;
		step = 'connecting';
		desktopEnded = '';
		const targetHop: Hop | null =
			kind === 'ssh'
				? { label: session.name || target, host: session.host, port, login: savedLogin(session, found.credentials, found.folders), session }
				: null;
		try {
			const https = HTTPS.has(kind);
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
				{ unreadable: t('web.ssh_key_unreadable'), failed: t('web.ssh_auth_failed') },
				!https
			);
			chain = opened.chain;
			if (gone) {
				// The tab was closed while connecting.
				opened.tcp?.free();
				await chain.close();
				return;
			}
			if (kind === 'ssh' && targetHop) login = { username: targetHop.login.username };
			if (https) {
				startHttps(agent);
				return;
			}
			if (desktop) {
				if (kind === 'vnc' && session.vnc?.encryption) throw new SshError('web.desktop_vnc_encryption');
				desktopTcp = opened.tcp;
				if (kind === 'rdp') await beginDesktopRdp();
				desktopKey++;
				step = 'desktop';
				return;
			}
			await startTerminal(opened.tcp);
		} catch (e) {
			fail(e);
		}
	}

	/** An HTTPS session: the app's pages, each request on a connection
	 *  through the route (the SSH hops stay open; the agent gives a new pass
	 *  for each connection). */
	function startHttps(agent: string) {
		const p = routePlan;
		const opened = chain;
		if (!p || !opened) return;
		login = { username: savedLogin(session, found.credentials, found.folders).username };
		httpsSession = {
			kind: kind as 'proxmox' | 'bmc',
			found,
			opener: async () => {
				const via = opened.last;
				try {
					return via ? await WebTcp.through(via, p.host, p.port) : await connectTcp(agent, p.host, p.port);
				} catch (e) {
					const err = wasmError(e);
					throw new Error(t(err.key, err.params));
				}
			}
		};
		step = 'https';
	}

	/** A Proxmox console, through its session's open login. */
	async function startConsole() {
		const target = consoleOf?.target;
		const pve = proxmoxFor(session.id);
		if (!target || !pve) {
			message = t('web.https_console_closed');
			step = 'error';
			return;
		}
		step = 'connecting';
		desktopEnded = '';
		try {
			if (consoleOf?.kind === 'vnc') {
				const opened = (await pve.vnc(target)) as { tcp: WebTcp; password: string };
				desktopTcp = opened.tcp;
				consolePassword = opened.password;
				desktopKey++;
				step = 'desktop';
			} else {
				await startTerminal((await pve.term(target)) as WebTcp);
			}
		} catch (e) {
			message = proxmoxError(e instanceof Error ? e.message : e);
			step = 'error';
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
		term = new Terminal(sessionTerminalOptions());
		fit = new FitAddon();
		term.loadAddon(fit);
		term.open(termEl!);
		fit.fit();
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
			// A Proxmox console is logged in already: nothing typed for it.
			const saved = consoleOf ? { username: '', password: '' } : savedLogin(session, found.credentials, found.folders);
			login = { username: saved.username };
			telnet = WebTelnet.start(
				tcp,
				session.telnet && !consoleOf ? JSON.stringify(session.telnet) : '',
				term.cols,
				term.rows,
				saved.username || undefined,
				saved.password || undefined,
				onData,
				onClose
			);
			term.onData((data) => send(data));
			term.onResize(({ cols, rows }) => void telnet?.resize(cols, rows));
		} else {
			const ssh = chain?.last;
			if (!ssh) return;
			term.onData((data) => send(data));
			term.onResize(({ cols, rows }) => void ssh.resize(cols, rows));
			let last = Date.now();
			await ssh.openShell(termType(), term.cols, term.rows, (data: Uint8Array) => ((last = Date.now()), onData(data)), onClose);
			if (afterLogin) typeWhenQuiet(afterLogin, () => last);
		}
		if (active) term.focus();
	}

	const encoder = new TextEncoder();

	/** Type `command` once the shell has been quiet for a moment (its
	 *  prompt is up), at the latest after five seconds, as the app does. */
	function typeWhenQuiet(command: string, lastOutput: () => number) {
		const started = Date.now();
		const timer = setInterval(() => {
			if (step !== 'terminal') return clearInterval(timer);
			if (Date.now() - lastOutput() >= 600 || Date.now() - started >= 5000) {
				clearInterval(timer);
				send(`${command}\r`);
			}
		}, 150);
	}

	/** The terminal type the session announces (TERM), as the app does. */
	function termType(): string {
		const term = session.terminal?.term;
		return typeof term === 'string' && term.trim() && term.trim().length <= 64 && /^[\x21-\x7e]+$/.test(term.trim()) ? term.trim() : 'xterm-256color';
	}

	/** Typed or tapped input to the server: a key held on the key row
	 *  applies, and Backspace sends what the session says (SSH; Telnet's
	 *  own settings do that for it). */
	function send(data: string) {
		let out = withModifiers(data, held);
		if (held.ctrl || held.alt) held = { ctrl: false, alt: false };
		if (kind === 'ssh' && session.terminal?.backspace === 'ctrlh') out = out.replaceAll('\x7f', '\b');
		const bytes = encoder.encode(out);
		if (kind === 'telnet') void telnet?.write(bytes).catch(() => undefined);
		else void chain?.last?.write(bytes).catch(() => undefined);
	}

	/** A snippet into the terminal; `run` presses Enter after it. */
	function pickSnippet(command: string, run: boolean) {
		showSnippets = false;
		term?.paste(command);
		if (run) send('\r');
		term?.focus();
	}

	/** Bytes from the key row, as typed (no modifiers left to apply). */
	function sendKey(seq: string) {
		const bytes = encoder.encode(seq);
		if (kind === 'telnet') void telnet?.write(bytes).catch(() => undefined);
		else void chain?.last?.write(bytes).catch(() => undefined);
		term?.focus();
	}

	/** RDP: TLS to the server, then its certificate checked like an SSH host key. */
	async function beginDesktopRdp() {
		const tcp = desktopTcp;
		desktopTcp = null;
		if (!tcp) throw new Error('no connection');
		const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
		login = { username: saved.username };
		rdpPassword = saved.password ?? '';
		// The desktop as big as the tab (the bar above it taken off), unless
		// the session asks for a fixed size.
		const fixed = fixedSize(session.rdp?.resolution);
		const width = fixed?.width ?? Math.max(640, Math.round(root?.clientWidth ?? 1024));
		const height = fixed?.height ?? Math.max(480, Math.round((root?.clientHeight ?? 800) - 90));
		const start = await beginRdp(
			tcp,
			session.host ?? '',
			{ username: saved.username ?? '', password: rdpPassword, domain: saved.domain ?? session.domain ?? '' },
			width,
			height,
			session.rdp && typeof session.rdp === 'object' ? session.rdp : undefined
		);
		const cert = start.certificate() as { algorithm: string; fingerprint: string };
		// Kept apart from SSH keys of the same host, as the app does.
		const certTarget = `rdp:${session.host}:${port}`;
		const check = await checkHostKey(session, certTarget, cert);
		if (check !== 'known') {
			promptHop = { label: session.name || target, host: session.host, port, login: saved, session } as Hop;
			hostKey = cert;
			hostCheck = check;
			if (!(await ask<boolean>('hostkey'))) {
				start.free();
				throw new Cancelled();
			}
			if (check === 'new') await trustHostKey(certTarget, cert.fingerprint);
		}
		rdpStart = start;
	}

	/** Starts the remote desktop on DesktopView's screen. */
	function startDesktop(screen: Screen): Promise<Remote> {
		if (kind === 'rdp') {
			const start = rdpStart;
			rdpStart = null;
			if (!start) return Promise.reject(new Error('no connection'));
			return startRdp(start, rdpPassword, screen, { fixed: !!fixedSize(session.rdp?.resolution), clipboard: session.rdp_clipboard !== 'off' });
		}
		const tcp = desktopTcp;
		desktopTcp = null;
		if (!tcp) return Promise.reject(new Error('no connection'));
		if (consoleOf) {
			// Proxmox's own console: its ticket's password, never the session's.
			return startVnc(tcp, { username: '', password: consolePassword, privatePath: true }, screen, keysymForEvent);
		}
		const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
		login = { username: saved.username };
		return startVnc(
			tcp,
			{ username: saved.username ?? '', password: saved.password ?? '', privatePath: (routePlan?.hops.length ?? 0) > 0 },
			screen,
			keysymForEvent
		);
	}

	async function desktopFailed(e: unknown) {
		if (e instanceof DesktopLoginError && !consoleOf) {
			const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
			promptHop = { label: session.name || target, host: session.host, port, login: saved, session } as Hop;
			login = { username: saved.username ?? '', password: '' };
			loginError = e.reason === 'wrong_password' ? t('web.ssh_auth_failed') : '';
			const next = await ask<Login | null>('login');
			if (!next) {
				onclose();
				return;
			}
			desktopLogin = next;
			await chain?.close();
			chain = null;
			// A fresh plan: logging in forgets each hop's saved secret.
			routePlan = planRoute(found, lookup);
			await connect(lastAgent);
			return;
		}
		fail(e);
	}

	function desktopClosed(error: string | null) {
		desktopEnded = error ? t('web.ssh_error_connect', { reason: error }) : t('web.ssh_closed');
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
		rdpStart?.free();
		rdpStart = null;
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

<section class="session" bind:this={root}>
	<header>
		<strong>{session.name}</strong>
		<span class="muted mono">{login.username ? `${login.username}@` : ''}{target}</span>
		{#if agentName || hops.length}
			<span class="muted">· {t('web.ssh_via', { agent: [agentName, ...hops].filter(Boolean).join(' → ') })}</span>
		{/if}
		<span class="spacer"></span>
		{#if step === 'terminal'}
			<span class="anchor">
				<button class:on={showSnippets} onclick={() => (showSnippets = !showSnippets)} aria-pressed={showSnippets} aria-haspopup="dialog">{t('web.term_snippets')}</button>
				{#if showSnippets}
					<SnippetsMenu {snippets} onpick={pickSnippet} onclose={() => ((showSnippets = false), term?.focus())} />
				{/if}
			</span>
			{#if keyRow}
				<button class:on={showKeys} onclick={() => (showKeys = !showKeys)} aria-pressed={showKeys}>{t('web.term_keys')}</button>
			{/if}
		{/if}
		{#if kind === 'ssh' && (step === 'terminal' || step === 'closed')}
			<button class:on={showFiles} onclick={toggleFiles} aria-pressed={showFiles}>{t('web.files')}</button>
		{/if}
		{#if step === 'terminal' || step === 'https' || (step === 'desktop' && !desktopEnded)}<button onclick={disconnect}>{t('web.disconnect')}</button>{/if}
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
				<button class="primary" type="submit" disabled={!login.username && !desktop}>{t('web.ssh_login')}</button>
				<button type="button" onclick={() => reply(null)}>{t('web.cancel')}</button>
			</div>
		</form>
	{:else if step === 'error'}
		<div class="card">
			<p class="error">{message}</p>
			<button onclick={onclose}>{t('web.close_tab')}</button>
		</div>
	{/if}
	{#if step === 'https' && httpsSession}
		<HttpsPanel session={httpsSession} title={session.name || target} {active} />
	{/if}
	{#if step === 'desktop'}
		{#key desktopKey}
			<DesktopView start={startDesktop} {active} onclosed={desktopClosed} onfailed={desktopFailed} />
		{/key}
		{#if desktopEnded}
			<p class="muted closed">{desktopEnded} <button onclick={onclose}>{t('web.close_tab')}</button></p>
		{/if}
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
		{#if step === 'terminal' && keyRow && showKeys}
			<KeyBar bind:held appCursor={() => term?.modes.applicationCursorKeysMode ?? false} send={sendKey} />
		{/if}
		{#if step === 'closed'}
			<p class="muted closed">{message} <button onclick={onclose}>{t('web.close_tab')}</button></p>
		{/if}
	{/if}
</section>

<style>
	.session {
		display: flex;
		flex-direction: column;
		height: 100%;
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
	.anchor {
		position: relative;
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
