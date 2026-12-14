<script lang="ts">
	import { onDestroy, onMount, tick } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { FitAddon } from '@xterm/addon-fit';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import { agents as listAgents, checkHostKey, hostPort, savedLogin, SshError, trustHostKey, WebTelnet, type Agent, type Login, type RdpStart, type VncStart, type WebSftp } from './lib/ssh';
	import { Cancelled, Chain, isProxy, open as openRoute, plan as planRoute, step as routeStep, type Found, type Hop, type Lookup, type Plan } from './lib/route';
	import FilesView from './FilesView.svelte';
	import DesktopView from './DesktopView.svelte';
	import { beginRdp, beginVnc, DesktopLoginError, fixedSize, startRdp, startVnc, type Remote, type Screen } from './lib/remote';
	import { keysymForEvent } from '#lib/vnc/keysym.js';
	import { prefs, terminalOptions } from './lib/prefs.svelte';
	import KeyBar from './KeyBar.svelte';
	import SnippetsMenu from './SnippetsMenu.svelte';
	import { withModifiers, type Held } from './lib/keybar';
	import type { Snippet } from './lib/vault';

	interface Props {
		found: Found;
		lookup: Lookup;
		/** The tab is showing. */
		active: boolean;
		/** The person's snippets. */
		snippets?: Snippet[];
		onclose: () => void;
	}
	let { found, lookup, active, snippets = [], onclose }: Props = $props();

	type Step = 'agents' | 'connecting' | 'hostkey' | 'login' | 'terminal' | 'closed' | 'desktop' | 'error';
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
	/** VNC with encryption: TLS running, its certificate accepted; not logged in yet. */
	let vncStart: VncStart | null = null;
	let rdpPassword = '';
	let root: HTMLElement | undefined = $state();
	let desktopKey = $state(0);
	let desktopEnded = $state('');
	/** The login a remote desktop asked for again (wrong or missing password). */
	let desktopLogin: Login | null = null;
	let lastAgent = '';

	let answer: ((value: any) => void) | null = null;
	/** Ends the connecting in progress (the tab closed). */
	let connecting: AbortController | null = null;
	/** The login asks for a user name (a VNC server that wants one). */
	let needUser = $state(false);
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
	const kind: string = $derived(session.kind ?? 'ssh');
	const DESKTOPS = new Set(['vnc', 'rdp']);
	const desktop = $derived(DESKTOPS.has(kind));
	const DEFAULT_PORT: Record<string, number> = { telnet: 23, vnc: 5900, rdp: 3389 };
	const port: number = $derived(Number(session.port) || DEFAULT_PORT[kind] || 22);
	const target = $derived(hostPort(session.host ?? '', port));

	function fail(e: unknown) {
		// A tab closed while connecting has nothing left to show.
		if (gone) return;
		if (e instanceof Cancelled) {
			onclose();
			return;
		}
		message = e instanceof SshError ? t(e.key, e.params) : t('web.ssh_error_connect', { reason: String(e) });
		step = 'error';
	}

	onMount(async () => {
		if (kind !== 'ssh' && kind !== 'telnet' && !DESKTOPS.has(kind)) {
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
		if (!routePlan || gone) return;
		lastAgent = agent;
		connecting?.abort();
		const abort = new AbortController();
		connecting = abort;
		step = 'connecting';
		desktopEnded = '';
		const targetHop: Hop | null =
			kind === 'ssh'
				? { label: session.name || target, host: session.host, port, login: savedLogin(session, found.credentials, found.folders), session }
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
				{ unreadable: t('web.ssh_key_unreadable'), failed: t('web.ssh_auth_failed') },
				abort.signal
			);
			chain = opened.chain;
			if (gone) {
				// The tab was closed while connecting.
				opened.tcp?.free();
				await chain.close();
				return;
			}
			if (kind === 'ssh' && targetHop) login = { username: targetHop.login.username };
			if (desktop) {
				desktopTcp = opened.tcp;
				if (kind === 'rdp') await beginDesktopRdp(abort.signal);
				if (kind === 'vnc' && vncEncryption()) await beginDesktopVnc(abort.signal);
				if (gone) return;
				desktopKey++;
				step = 'desktop';
				return;
			}
			await startTerminal(opened.tcp);
		} catch (e) {
			// A refused or missing desktop login asks, then connects again.
			if (e instanceof DesktopLoginError && !gone) {
				await desktopFailed(e);
				return;
			}
			fail(e);
		} finally {
			if (connecting === abort) connecting = null;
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
			const saved = savedLogin(session, found.credentials, found.folders);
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
			term.onData((data) => send(data));
			term.onResize(({ cols, rows }) => void telnet?.resize(cols, rows));
		} else {
			const ssh = chain?.last;
			if (!ssh) return;
			term.onData((data) => send(data));
			term.onResize(({ cols, rows }) => void ssh.resize(cols, rows));
			await ssh.openShell(termType(), term.cols, term.rows, onData, onClose);
		}
		if (active) term.focus();
	}

	const encoder = new TextEncoder();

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
	async function beginDesktopRdp(signal: AbortSignal) {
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
		const start = await routeStep(signal, target, (stop) =>
			beginRdp(
				tcp,
				session.host ?? '',
				{ username: saved.username ?? '', password: rdpPassword, domain: saved.domain ?? session.domain ?? '' },
				width,
				height,
				session.rdp && typeof session.rdp === 'object' ? session.rdp : undefined,
				stop
			)
		);
		const cert = start.certificate() as { algorithm: string; fingerprint: string };
		// Kept apart from SSH keys of the same host, as the app does.
		const certTarget = `rdp:${session.host}:${port}`;
		const check = await checkHostKey(session, certTarget, cert);
		if (gone) {
			start.free();
			throw new Cancelled();
		}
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

	/** The VNC session's encryption, as the app reads it. */
	function vncEncryption(): 'vencrypt' | 'tls' | null {
		const e = session.vnc?.encryption;
		return e === 'vencrypt' || e === 'tls' ? e : null;
	}

	/** VNC with encryption: TLS to the server, then its certificate checked
	 *  against the session's trusted ones (as the app saves them) and the
	 *  ones this browser trusted before. */
	async function beginDesktopVnc(signal: AbortSignal) {
		const tcp = desktopTcp;
		desktopTcp = null;
		const encryption = vncEncryption();
		if (!tcp || !encryption) throw new Error('no connection');
		const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
		// The connection is the step's from here: closing the tab drops it.
		const start = await routeStep(signal, target, (stop) => beginVnc(tcp, encryption, session.host ?? '', !!saved.username, stop));
		const cert = start.certificate() as { algorithm: string; fingerprint: string };
		const trusted: string[] = Array.isArray(session.vnc?.certs) ? session.vnc.certs : [];
		const certTarget = `vnc:${session.host}:${port}`;
		let check = trusted.includes(cert.fingerprint) ? 'known' : await checkHostKey(null, certTarget, cert);
		if (gone) {
			start.free();
			throw new Cancelled();
		}
		// The session trusts another certificate: this one is a change.
		if (check === 'new' && trusted.length > 0) check = 'changed';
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
		vncStart = start;
	}

	/** Nobody can read the way to the server: its last step is an SSH server. */
	function privateWay(): boolean {
		const last = routePlan?.hops.at(-1);
		return !!last && !isProxy(last);
	}

	/** How long a remote desktop's login may take once its connection is open. */
	const DESKTOP_LOGIN_SECONDS = 60;

	/** Starts the remote desktop on DesktopView's screen; `signal` (the
	 *  view going away) ends the login and drops its connection. */
	function startDesktop(screen: Screen, signal: AbortSignal): Promise<Remote> {
		if (kind === 'rdp') {
			const start = rdpStart;
			rdpStart = null;
			if (!start) return Promise.reject(new Error('no connection'));
			if (signal.aborted) {
				start.free();
				return Promise.reject(new Cancelled());
			}
			const look = { fixed: !!fixedSize(session.rdp?.resolution), clipboard: session.rdp_clipboard !== 'off' };
			return routeStep(signal, target, (stop) => startRdp(start, rdpPassword, screen, look, stop), DESKTOP_LOGIN_SECONDS);
		}
		const conn = vncStart ?? desktopTcp;
		vncStart = null;
		desktopTcp = null;
		if (!conn) return Promise.reject(new Error('no connection'));
		if (signal.aborted) {
			conn.free();
			return Promise.reject(new Cancelled());
		}
		const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
		login = { username: saved.username };
		const vncLogin = { username: saved.username ?? '', password: saved.password ?? '', privatePath: privateWay() };
		return routeStep(signal, target, (stop) => startVnc(conn, vncLogin, screen, keysymForEvent, stop), DESKTOP_LOGIN_SECONDS);
	}

	async function desktopFailed(e: unknown) {
		if (e instanceof DesktopLoginError) {
			const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
			promptHop = { label: session.name || target, host: session.host, port, login: saved, session } as Hop;
			login = { username: saved.username ?? '', password: '' };
			needUser = e.reason === 'needs_username';
			loginError = e.reason === 'wrong_password' ? t('web.ssh_auth_failed') : needUser ? t('web.desktop_needs_username') : '';
			const next = await ask<Login | null>('login');
			needUser = false;
			if (!next || gone) {
				if (!gone) onclose();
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
		// Ends a step still waiting on the network; it drops its connection.
		connecting?.abort();
		connecting = null;
		if (answer) {
			const done = answer;
			answer = null;
			done(step === 'hostkey' ? false : null);
		}
		rdpStart?.free();
		rdpStart = null;
		vncStart?.free();
		vncStart = null;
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
		{#if step === 'terminal' || (step === 'desktop' && !desktopEnded)}<button onclick={disconnect}>{t('web.disconnect')}</button>{/if}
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
				<button class="primary" type="submit" disabled={!login.username && (!desktop || needUser)}>{t('web.ssh_login')}</button>
				<button type="button" onclick={() => reply(null)}>{t('web.cancel')}</button>
			</div>
		</form>
	{:else if step === 'error'}
		<div class="card">
			<p class="error">{message}</p>
			<button onclick={onclose}>{t('web.close_tab')}</button>
		</div>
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
