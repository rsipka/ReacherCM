<script lang="ts">
	import { onDestroy, onMount, tick, untrack } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { FitAddon } from '@xterm/addon-fit';
	import { SearchAddon } from '@xterm/addon-search';
	import MonitoringBar from './MonitoringBar.svelte';
	import { monitoringWanted } from './lib/monitoring';
	import { openSizedShell } from './lib/ssh-size';
	import { LineClock, gutterTime, numberWidth } from '#lib/terminal/gutter.js';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import { automaticAgent } from './lib/agent-choice';
	import { agents as listAgents, checkHostKey, hostPort, savedLogin, SshError, trustHostKey, WebCommandCapture, WebTelnet, type Agent, type Login, type RdpStart, type VncStart, type WebSftp, type WebTcp } from './lib/ssh';
	import { Cancelled, Chain, defaultPort, isProxy, open as openRoute, plan as planRoute, step as routeStep, type Found, type Hop, type Lookup, type Plan } from './lib/route';
	import DualFiles from './files/DualFiles.svelte';
	import { registerSource } from './lib/files/sources.svelte';
	import DesktopView from './DesktopView.svelte';
	import { beginRdp, beginVnc, DesktopLoginError, fixedSize, startRdp, startVnc, type Remote, type Screen } from './lib/remote';
	import { createH264, h264Supported } from './lib/h264';
	import { keysymForEvent } from '#lib/vnc/keysym.js';
	import { terminalExit } from './lib/terminal-exit';
	import { PrefsError, savePrefs, prefs, sessionPalette, terminalOptions } from './lib/prefs.svelte';
	import FindBar from './FindBar.svelte';
	import LogViewer from './LogViewer.svelte';
	import { expandLogName, download, LOG_LIMIT, SessionLog, type LogKind, type ViewedLog } from './lib/session-log';
	import KeyBar from './KeyBar.svelte';
	import SnippetsMenu from './SnippetsMenu.svelte';
	import CommandPicker from './CommandPicker.svelte';
	import { beginHistory, type ServerCommand } from './lib/history.svelte';
	import { withModifiers, type Held } from './lib/keybar';
	import type { Snippet } from './lib/vault';
	import HttpsPanel from './HttpsPanel.svelte';
	import { proxmoxFor, tabKey, unregisterHttps, type HttpsKind, type HttpsSession } from './lib/https';
	import { proxmoxError } from '#lib/components/proxmox/proxmox-format.js';
	import type { ProxmoxConsole } from '#lib/ipc/proxmox.js';
	import type { Direction } from '#lib/terminal/split.js';
	import { BROADCAST_ICON, isTerminalReply, TYPED_WINDOW_MS } from '#lib/terminal/broadcast.js';
	import { broadcastKey, broadcastPaste, broadcastTargets, broadcastTyped, registerTerminal, toggleBroadcast } from './lib/broadcast.svelte';
	import { MIDDLE_CLICK_PASTE_MS, rightClickAction } from '#lib/terminal/mouse.js';
	import { addToast } from './desk/toasts.svelte';

	interface Props {
		found: Found;
		lookup: Lookup;
		/** The tab is showing. */
		active: boolean;
		/** Grows each time this tab is chosen on purpose: the terminal takes the keyboard. */
		focusRequest?: number;
		/** The person's snippets. */
		snippets?: Snippet[];
		/** A Proxmox console of `found` (a Proxmox session whose tab is open). */
		consoleOf?: { kind: 'vnc' | 'term'; target: ProxmoxConsole } | null;
		/** Typed once the SSH shell is quiet after logging in (a BMC's serial console command). */
		afterLogin?: string;
		/** The tab's id, for broadcast input. */
		tabId?: string;
		/** Split view: whether another tab can come beside this one, and whether this one is in a split. */
		split?: { can: boolean; inSplit: boolean; onsplit: (dir: Direction) => void; onremove: () => void; onunsplit: () => void };
		retry?: { id: string; name: string };
		reconnectError?: string;
		onready: () => void;
		onfailed: (reason: string) => void;
		onreconnect: (id: string, name: string) => void;
		onclose: () => void;
	}
	let { found, lookup, active, focusRequest = 0, snippets = [], tabId = '', split, consoleOf = null, afterLogin = '', retry, reconnectError, onready, onfailed, onreconnect, onclose }: Props = $props();

	type Step = 'agents' | 'connecting' | 'hostkey' | 'login' | 'terminal' | 'closed' | 'desktop' | 'files' | 'https' | 'error';
	let step = $state<Step>('connecting');
	let message = $state('');
	let progress = $state('');
	let agentList = $state<Agent[]>([]);
	let agentName = $state('');
	let agentNotice = $state('');
	const anyOnline = $derived(agentList.some(agent => agent.online));
	/** The route's WireGuard tunnel is left out: the agent picked replaces it. */
	let wireguardSkipped = $state(false);
	let hops = $state<string[]>([]);
	let promptHop = $state<Hop | null>(null);
	let hostKey = $state<{ algorithm: string; fingerprint: string } | null>(null);
	let hostCheck = $state<'new' | 'changed'>('new');
	let login = $state<Login>({ username: '' });
	let loginError = $state('');
	let showFiles = $state(false);
	let sftp: WebSftp | null = null;
	let sftpOpening: Promise<WebSftp> | null = null;
	let filesFocus = $state(0);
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
	/** RDP: the graphics pipeline asked for after a server hung up on an
	 *  attempt without it (GNOME Remote Desktop), as the app retries. */
	let forceGfx = false;

	let answer: ((value: any) => void) | null = null;
	/** Ends the connecting in progress (the tab closed). */
	let connecting: AbortController | null = null;
	/** The login asks for a user name (a VNC server that wants one). */
	let needUser = $state(false);
	let chain: Chain | null = null;
	let monitorSsh = $state.raw<import('./lib/ssh').WebSsh | null>(null);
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
		const options = terminalOptions(PHONE, found.raw.terminal_theme);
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
		scheduleGutter();
	});
	/** The terminal's own colours (the session's theme, else the defaults). */
	const termBg = $derived(sessionPalette(found.raw.terminal_theme)?.background ?? '#000');
	const termFg = $derived(sessionPalette(found.raw.terminal_theme)?.foreground ?? '#ccc');

	// ---- Mouse: right-click menu, copy and paste (#lib/terminal/mouse) -----
	// The app's synced Settings > Input: a right click opens a menu, pastes
	// (as PuTTY) or copies the selection else pastes; Ctrl+right click
	// always opens the menu; a program that tracks the mouse gets the click
	// unless Shift is held. Copy on select, and middle-click paste.
	let termMenu = $state<{ x: number; y: number; selection: boolean } | null>(null);
	let termMenuEl = $state<HTMLElement | undefined>();
	// Keys go to the menu while it is open; Escape closes it, wherever the
	// focus went (xterm takes it back on the button's release).
	$effect(() => {
		if (!termMenu) return;
		termMenuEl?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus();
		const onKey = (e: KeyboardEvent) => {
			if (e.key !== 'Escape') return;
			e.preventDefault();
			e.stopPropagation();
			menuAct(() => {});
		};
		addEventListener('keydown', onKey, true);
		return () => removeEventListener('keydown', onKey, true);
	});

	async function copySelection(keep = false) {
		const text = term?.hasSelection() ? term.getSelection() : '';
		if (!text) return;
		try {
			await navigator.clipboard.writeText(text);
		} catch {
			addToast(t('web.copy_blocked'), 'error');
			return;
		}
		if (!keep) term?.clearSelection();
	}

	/** Where a paste was asked to go, taken when the user asked for it. */
	function pasteTarget() {
		return { term, targets: broadcastTargets().join('\n') };
	}

	/** The clipboard into the terminal, as a paste (and to the broadcast). */
	async function pasteClipboard(target = pasteTarget()) {
		// Reading the clipboard (or the middle click's wait before it) can
		// take a while, and by then this terminal or the broadcast's
		// terminals may have changed. Then nothing is pasted.
		const { term: asked, targets } = target;
		const changed = () => broadcastTargets().join('\n') !== targets;
		if (!asked || asked !== term || gone) return;
		if (changed()) {
			addToast(t('web.paste_broadcast_changed'), 'info');
			return;
		}
		let text = '';
		try {
			text = (await navigator.clipboard.readText()) ?? '';
		} catch {
			// The browser keeps the clipboard to itself (Firefox without the
			// permission, an insecure page): its own paste key still works.
			addToast(t('web.paste_blocked'), 'error');
			return;
		}
		if (!text || !term || term !== asked || gone || step !== 'terminal') return;
		if (changed()) {
			addToast(t('web.paste_broadcast_changed'), 'info');
			return;
		}
		markUserInput();
		sharePaste(text, () => term?.paste(text));
		term.focus();
	}

	function openTermMenu(x: number, y: number) {
		if (!term) return;
		// Escape closes the menu; it is not for the shell as well.
		term.blur();
		termMenu = { x: Math.min(x, innerWidth - 200), y: Math.min(y, innerHeight - 220), selection: term.hasSelection() };
	}

	function menuAct(action: () => void) {
		termMenu = null;
		action();
		term?.focus();
	}

	let middleAt = -Infinity;
	let middlePasted = false;
	let middleBlocked = false;
	const LINUX = /Linux/.test(navigator.platform) && !/Android/.test(navigator.userAgent);

	/** Wire the mouse to the terminal; returns how to undo it. */
	function terminalMouse(el: HTMLElement): () => void {
		const tracking = () => term?.modes.mouseTrackingMode !== 'none';
		const onContextMenu = (e: MouseEvent) => {
			if (!term) return;
			e.preventDefault();
			const action = rightClickAction({ mode: prefs.rightClick, hasSelection: term.hasSelection(), mouseTracking: tracking(), shift: e.shiftKey, ctrl: e.ctrlKey });
			if (action === 'menu') openTermMenu(e.clientX, e.clientY);
			else if (action === 'copy') void copySelection();
			else if (action === 'paste') void pasteClipboard();
		};
		// Copy on select: once the button that made the selection is let go
		// (maybe outside the terminal); the selection stays on screen.
		const onSelectEnd = () => {
			removeEventListener('mouseup', onSelectEnd, true);
			setTimeout(() => prefs.copyOnSelect && void copySelection(true));
		};
		const onDown = (e: MouseEvent) => {
			if (e.button === 0) {
				removeEventListener('mouseup', onSelectEnd, true);
				addEventListener('mouseup', onSelectEnd, true);
			}
			if (e.button === 1) {
				middleAt = performance.now();
				middlePasted = false;
				middleBlocked = !prefs.middleClickPaste || (tracking() && !e.shiftKey);
				// Elsewhere a middle click starts scrolling; on Linux the
				// browser pastes the selection itself (a paste event).
				if (!LINUX) e.preventDefault();
			}
		};
		const onAux = (e: MouseEvent) => {
			if (e.button !== 1 || middleBlocked) return;
			// Taken at the click: a terminal that joins the broadcast while
			// this waits is not a target.
			const target = pasteTarget();
			setTimeout(() => !middlePasted && void pasteClipboard(target), 60);
		};
		// Linux's own middle-click paste: let it through, or stop it when
		// the setting is off or the program has the mouse.
		const onPaste = (e: ClipboardEvent) => {
			if (performance.now() - middleAt > MIDDLE_CLICK_PASTE_MS) return;
			if (middleBlocked) {
				e.preventDefault();
				e.stopImmediatePropagation();
			} else middlePasted = true;
		};
		// A key (Ctrl+V, Shift+Insert, Edit > Paste after it) is not the
		// middle click: its paste is never taken for the mouse's.
		const onKey = () => {
			middleAt = -Infinity;
		};
		el.addEventListener('keydown', onKey, true);
		el.addEventListener('contextmenu', onContextMenu, true);
		el.addEventListener('mousedown', onDown, true);
		el.addEventListener('auxclick', onAux, true);
		el.addEventListener('paste', onPaste, true);
		return () => {
			removeEventListener('mouseup', onSelectEnd, true);
			el.removeEventListener('keydown', onKey, true);
			el.removeEventListener('contextmenu', onContextMenu, true);
			el.removeEventListener('mousedown', onDown, true);
			el.removeEventListener('auxclick', onAux, true);
			el.removeEventListener('paste', onPaste, true);
		};
	}
	let undoMouse: (() => void) | null = null;

	// ---- Find (as the app's terminal bar) ---------------------------------
	let search = $state<SearchAddon | null>(null);
	let finding = $state<{ initial: string } | null>(null);
	let findBar = $state<ReturnType<typeof FindBar> | undefined>();

	function openFind() {
		const selected = term?.getSelection() ?? '';
		const initial = selected && !selected.includes('\n') ? selected : '';
		if (finding) findBar?.focus(initial);
		else finding = { initial };
	}

	function closeFind() {
		finding = null;
		term?.clearSelection();
		term?.focus();
	}

	// ---- Line numbers and times (#lib/terminal/gutter, as the app) ---------
	// Times are taken from the start, so showing the column later still
	// shows when earlier lines came. Phones hide it unless the setting says
	// otherwise; each tab can show or hide it for itself until it closes.
	let clock: LineClock | null = null;
	let gutterChoice = $state<boolean | null>(null);
	const gutterEnabled = $derived(prefs.lineNumbers || prefs.timestamps);
	const gutterOn = $derived(gutterEnabled && (gutterChoice ?? (!PHONE || prefs.gutterPhones)));
	let gutterRows = $state<{ num: string; time: string }[]>([]);
	let gutterRowHeight = $state(17);
	let gutterTop = $state(0);
	let gutterNumWidth = $state(5);
	let gutterFrame = 0;
	let termRow: HTMLDivElement | undefined = $state();

	function toggleGutter() {
		const next = !gutterOn;
		gutterChoice = next === (!PHONE || prefs.gutterPhones) ? null : next;
		void tick().then(() => fit?.fit());
	}

	function scheduleGutter() {
		if (!gutterOn || gutterFrame) return;
		gutterFrame = requestAnimationFrame(() => {
			gutterFrame = 0;
			drawGutter();
		});
	}

	function drawGutter() {
		if (!term || !clock || !termRow) return;
		const screen = term.element?.querySelector<HTMLElement>('.xterm-screen');
		if (screen && term.rows > 0) {
			const box = screen.getBoundingClientRect();
			if (box.height > 0) {
				gutterRowHeight = box.height / term.rows;
				gutterTop = box.top - termRow.getBoundingClientRect().top;
			}
		}
		gutterNumWidth = numberWidth(clock.lastLine);
		gutterRows = clock.rows().map((r) => ({
			num: r ? String(r.line) : '',
			time: r && r.time !== undefined ? gutterTime(r.time) : ''
		}));
	}

	$effect(() => {
		if (gutterOn && term) {
			void tick().then(() => {
				fit?.fit();
				scheduleGutter();
			});
		}
	});

	$effect(() => {
		const lines = sessionTerminalOptions().scrollback;
		clock?.setKeep(lines);
	});

	// ---- Session logging (Settings > Terminal > Session logging) -----------
	let log = $state<SessionLog | null>(null);
	/** Bumped as the log changes, for its size and state. */
	let logTick = $state(0);
	let logMenu = $state(false);
	let viewing = $state<ViewedLog | null>(null);
	let logTimer: ReturnType<typeof setInterval> | undefined;

	function startLog(kind: LogKind) {
		log = new SessionLog(kind, prefs.logHeader);
		clearInterval(logTimer);
		// The size in the menu, about once a second.
		logTimer = setInterval(() => logTick++, 1000);
	}

	function logName(): string {
		return expandLogName(prefs.logName, session.name ?? '', session.host ?? '', port, log?.started ?? new Date());
	}

	function viewLog() {
		logMenu = false;
		const current = log;
		if (!current) return;
		viewing = { name: logName(), bytes: current.data(), reload: () => current.data() };
	}

	function saveLog() {
		logMenu = false;
		if (log) download(logName(), log.data(), 'application/octet-stream');
	}

	function logAction(action: 'pause' | 'resume' | 'stop') {
		if (!log) return;
		log[action]();
		if (action === 'stop') clearInterval(logTimer);
		logTick++;
	}

	let logFile = $state<HTMLInputElement | undefined>();
	let logNotice = $state('');

	/** A log file from this computer, in the viewer. */
	async function openLogFile(e: Event) {
		const input = e.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		logNotice = '';
		if (file && file.size > LOG_LIMIT) {
			logNotice = t('web.log_file_too_large', { size: sizeLabel(LOG_LIMIT) });
			return;
		}
		if (file) viewing = { name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) };
	}

	function sizeLabel(n: number): string {
		if (n < 1024) return `${n} B`;
		if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
		return `${(n / 1024 / 1024).toFixed(1)} MB`;
	}

	const logStatus = $derived.by(() => {
		void logTick;
		if (!log) return '';
		if (log.full) return t('web.log_full', { size: sizeLabel(log.bytes) });
		if (log.state === 'stopped') return t('web.log_stopped', { size: sizeLabel(log.bytes) });
		if (log.state === 'paused') return t('web.log_paused', { size: sizeLabel(log.bytes) });
		return t('web.log_on', { size: sizeLabel(log.bytes) });
	});
	const logState = $derived.by(() => {
		void logTick;
		return log?.state ?? null;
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
	const os = $derived(typeof session.detected_os === 'string' ? session.detected_os.toLowerCase() : '');
	const monitoring = $derived(monitoringWanted(os, session.monitoring, prefs.serverMonitoring));
	/** An SFTP (or SCP) session: the file manager alone, no shell. */
	const filesOnly = $derived(kind === 'ssh' && (session.files === 'sftp' || session.files === 'scp'));
	/** Sessions of the app's API pages (HttpsPanel): over HTTPS, or the
	 *  session's own protocol (MQTT) on connections through the route. */
	const HTTPS = new Set(['proxmox', 'bmc', 's3', 'mqtt', 'k8s']);
	let httpsSession = $state<HttpsSession | null>(null);
	let httpsAbort: AbortController | null = null;
	/** This tab's key for its HTTPS logins (lib/https.ts). */
	const httpsKey = tabKey(String(untrack(() => found.raw.id)), crypto.randomUUID());
	/** A Proxmox console's VNC password (from its ticket). */
	let consolePassword = '';
	const port: number = $derived(defaultPort({ ...session, kind }));
	const target = $derived(hostPort(session.host ?? '', port));

	let openingReplacement = !!untrack(() => retry);

	$effect(() => {
		if (step === 'error' && openingReplacement && !gone) onfailed(message);
	});

	function fail(e: unknown) {
		// A tab closed while connecting has nothing left to show.
		if (gone) return;
		if (e instanceof Cancelled) {
			if (openingReplacement) onfailed('');
			else onclose();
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
			routePlan = planRoute(found, lookup, { replaceWireguard: true });
			// Reconnect through the agent used by this tab, even if the saved
			// agent has come back online. Only the newly validated plan changes.
			if (retry && !routePlan.wireguardSkipped) routePlan.agent = retry;
			hops = routePlan.hops.map((h) => h.label);
			wireguardSkipped = !!routePlan.wireguardSkipped;
			await discoverAgents('initial');
		} catch (e) {
			fail(e);
		}
	});

	$effect(() => {
		// Not on `active` alone: a pane also turns active when focus moves
		// into it, maybe onto one of its buttons, which must keep it.
		if (focusRequest && step === 'terminal' && !showFiles && untrack(() => active)) void tick().then(() => term?.focus());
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
		const mask: string[] = [];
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
					maskLogin: (hop, secret) => {
						if (hop === targetHop) mask.push(secret);
					},
					login: (hop, current, failed) => {
						promptHop = hop;
						login = { ...current };
						loginError = failed;
						return ask<Login | null>('login');
					}
				},
				{ unreadable: t('web.ssh_key_unreadable'), failed: t('web.ssh_auth_failed') },
				abort.signal,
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
			if (https && opened.dial) {
				startHttps(opened.dial, abort);
				return;
			}
			if (desktop) {
				desktopTcp = opened.tcp;
				if (kind === 'rdp') await beginDesktopRdp(abort.signal);
				if (kind === 'vnc' && vncEncryption()) await beginDesktopVnc(abort.signal);
				if (gone) return;
				desktopKey++;
				step = 'desktop';
				return;
			}
			if (kind === 'ssh') offerFiles();
			if (filesOnly) {
				step = 'files';
				filesFocus++;
				return;
			}
			await startTerminal(opened.tcp, mask);
		} catch (e) {
			if (!gone && !chain && e instanceof SshError && await offerAlternatives(agent, e)) return;
			// A refused or missing desktop login asks, then connects again.
			if (e instanceof DesktopLoginError && !gone) {
				await desktopFailed(e);
				return;
			}
			if (!(await retryWithGfx(e))) fail(e);
		} finally {
			if (connecting === abort) connecting = null;
		}
	}

	/** An HTTPS session: the app's pages, each request on a connection
	 *  through the route (the SSH hops stay open; the agent gives a new pass
	 *  for each connection). */
	function startHttps(dial: (host?: string) => Promise<WebTcp>, abort: AbortController) {
		// Ended with the tab (shutdown): a connection still opening stops.
		httpsAbort = abort;
		login = { username: savedLogin(session, found.credentials, found.folders).username };
		httpsSession = {
			kind: kind as HttpsKind,
			found,
			opener: async (host?: string) => {
				try {
					return await dial(host);
				} catch (e) {
					if (e instanceof SshError) throw new Error(t(e.key, e.params));
					throw e;
				}
			}
		};
		step = 'https';
	}

	/** A Proxmox console, through the open login of the tab it came from.
	 *  Closing this tab while it opens stops it (shutdown), and a stream
	 *  that still arrives late is dropped. */
	async function startConsole() {
		const target = consoleOf?.target;
		const pve = target ? proxmoxFor(target.sessionId) : null;
		if (!target || !pve) {
			message = t('web.https_console_closed');
			step = 'error';
			return;
		}
		const abort = new AbortController();
		connecting = abort;
		step = 'connecting';
		desktopEnded = '';
		try {
			if (consoleOf?.kind === 'vnc') {
				const opened = (await routeStep(abort.signal, target.vmid ? String(target.vmid) : target.node, (stop) => pve.vnc(target, stop), DESKTOP_LOGIN_SECONDS)) as {
					tcp: WebTcp;
					password: string;
				};
				if (gone) {
					opened.tcp.free();
					return;
				}
				desktopTcp = opened.tcp;
				consolePassword = opened.password;
				desktopKey++;
				step = 'desktop';
			} else {
				const tcp = (await routeStep(abort.signal, target.vmid ? String(target.vmid) : target.node, (stop) => pve.term(target, stop), DESKTOP_LOGIN_SECONDS)) as WebTcp;
				if (gone) {
					tcp.free();
					return;
				}
				await startTerminal(tcp);
			}
		} catch (e) {
			if (gone || e instanceof Cancelled) return;
			message = e instanceof SshError ? t(e.key, e.params) : proxmoxError(e instanceof Error ? e.message : e);
			step = 'error';
		} finally {
			if (connecting === abort) connecting = null;
		}
	}

	/**
	 * GNOME Remote Desktop serves only clients that offer the graphics
	 * pipeline and otherwise hangs up during the capabilities exchange (a
	 * bare Disconnect Provider Ultimatum). As the app does, try once more
	 * with it. True when a retry was started.
	 */
	async function retryWithGfx(e: unknown): Promise<boolean> {
		const reason = e instanceof Error ? e.message : String(e);
		if (kind !== 'rdp' || forceGfx || prefs.rdpGraphicsPipeline || !/disconnect provider ultimatum/i.test(reason)) return false;
		forceGfx = true;
		await chain?.close();
		chain = null;
		routePlan = planRoute(found, lookup, { replaceWireguard: true });
		step = 'connecting';
		await connect(lastAgent);
		return true;
	}

	// A pass can be refused after discovery or the agent can go offline
	// before the hub connects. Refresh once and leave the choice to the user.
	async function offerAlternatives(id: string, error: SshError): Promise<boolean> {
		const refused = error.key === 'web.ssh_error_access' || error.key === 'web.ssh_error_not_linked';
		if (!refused && error.key !== 'web.ssh_error_connect' && error.key !== 'web.route_timeout') return false;
		const refreshed = await listAgents().catch(() => null);
		if (gone) return true;
		if (!refused && (!refreshed || refreshed.some(agent => agent.id === id && agent.online))) return false;
		agentList = refreshed ?? [];
		agentNotice = t('web.ssh_agent_unavailable', { agent: agentName || id });
		agentName = '';
		step = 'agents';
		return true;
	}

	async function discoverAgents(mode: 'initial' | 'refresh') {
		if (!routePlan || gone) return;
		step = 'connecting';
		progress = '';
		agentNotice = '';
		try {
			agentList = await listAgents();
			if (gone) return;
			const selected = automaticAgent(routePlan, agentList, mode);
			if (selected) {
				await pickAgent(selected);
				return;
			}
			const saved = routePlan.agent;
			if (saved && !agentList.some(agent => agent.id === saved.id && agent.online)) agentNotice = t('web.ssh_agent_unavailable', { agent: saved.name || saved.id });
		} catch (e) {
			agentList = [];
			agentNotice = e instanceof SshError ? t(e.key, e.params) : t('web.error');
		}
		if (!gone) step = 'agents';
	}

	async function pickAgent(agent: Agent) {
		agentNotice = '';
		agentName = agent.name;
		await connect(agent.id);
	}

	function submitLogin(event: SubmitEvent) {
		event.preventDefault();
		reply({ ...login });
	}

	let reconnecting = false;
	let cleanExit = $state(false);
	let savingExit = $state(false);
	let reconnectButton = $state<HTMLButtonElement>();

	async function saveExitPreference(input: HTMLInputElement) {
		savingExit = true;
		try {
			await savePrefs({ closeTabOnExit: input.checked });
		} catch (error) {
			addToast(t(error instanceof PrefsError ? error.message : 'web.prefs_failed'), 'error');
		} finally {
			input.checked = prefs.closeTabOnExit;
			savingExit = false;
		}
	}

	async function startTerminal(tcp: import('./lib/ssh').WebTcp | null, mask: string[] = []) {
		step = 'terminal';
		await tick();
		if (gone) {
			// The tab closed meanwhile: its view is gone.
			tcp?.free();
			return;
		}
		term = new Terminal({ ...sessionTerminalOptions(), allowProposedApi: true });
		fit = new FitAddon();
		term.loadAddon(fit);
		search = new SearchAddon();
		term.loadAddon(search);
		term.open(termEl!);
		undoMouse = terminalMouse(termEl!);
		fit.fit();
		clock = new LineClock(term, term.options.scrollback ?? 0);
		clock.update(Date.now());
		term.onWriteParsed(() => {
			clock?.update(Date.now());
			scheduleGutter();
		});
		term.onRender(scheduleGutter);
		term.onScroll(scheduleGutter);
		term.onResize(scheduleGutter);
		// Ctrl+Shift+F finds, as in the app.
		term.attachCustomKeyEventHandler((e) => {
			if (e.type === 'keydown' && e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyF') {
				e.preventDefault();
				openFind();
				return false;
			}
			// Ctrl+Shift+S: the file manager, as the app's default key.
			if (e.type === 'keydown' && e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyS' && kind === 'ssh') {
				e.preventDefault();
				toggleFiles();
				return false;
			}
			// Ctrl+Shift+R: earlier commands, as in the app.
			if (e.type === 'keydown' && e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyR' && prefs.picker !== 'off') {
				e.preventDefault();
				showPicker = true;
				return false;
			}
			return true;
		});
		// Masked logs are the app's: the browser starts an unmasked one only when asked.
		if (prefs.logMode !== 'off' && !prefs.logMask) startLog(prefs.logMode);
		startCapture(mask);
		const onData = (data: Uint8Array) => {
			log?.push(data);
			term?.write(data);
			if (capture) foundEvents(capture.output(Date.now(), captureText.decode(data, { stream: true })));
		};
		const onClose = (status: unknown) => {
			if (gone || step === 'closed') return;
			const action = terminalExit(kind, status, prefs.closeTabOnExit);
			cleanExit = action === 'ended';
			if (typeof status === 'string') message = t('web.ssh_error_connect', { reason: status });
			else if (kind === 'ssh' && typeof status === 'number' && status !== 0) {
				message = t('web.ssh_closed_status', { status: String(status) });
			} else message = '';
			monitorSsh = null;
			step = 'closed';
			term?.blur();
			releaseCapture();
			const draining = history?.eof();
			if (tabId) registerTerminal(tabId, null);
			if (tabId) registerSource(tabId, null);
			log?.stop();
			clearInterval(logTimer);
			logTick++;
			if (action === 'close') {
				void Promise.resolve(draining).then(() => {
					if (!gone && step === 'closed' && !reconnecting) onclose();
				});
			} else void tick().then(() => {
				if (active && !gone) reconnectButton?.focus({ preventScroll: true });
			});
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
			joinBroadcast();
			term.onData(typedIn);
			term.onResize(({ cols, rows }) => void telnet?.resize(cols, rows));
		} else {
			const ssh = chain?.last;
			if (!ssh) return;
			term.onData(typedIn);
			joinBroadcast();
			let last = Date.now();
			await openSizedShell(
				term,
				(cols, rows) => ssh.openShell(termType(), cols, rows, (data: Uint8Array) => ((last = Date.now()), onData(data)), onClose),
				(cols, rows) => void ssh.resize(cols, rows),
				() => gone
			);
			if (!gone && step === 'terminal' && !afterLogin) monitorSsh = ssh;
			if (afterLogin) typeWhenQuiet(afterLogin, () => last);
		}
		if (gone) return;
		openingReplacement = false;
		onready();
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
		if (gone || step !== 'terminal') return;
		let out = withModifiers(data, held);
		if (held.ctrl || held.alt) held = { ctrl: false, alt: false };
		if (kind === 'ssh' && session.terminal?.backspace === 'ctrlh') out = out.replaceAll('\x7f', '\b');
		const bytes = encoder.encode(out);
		if (capture) foundEvents(capture.input(Date.now(), bytes));
		if (kind === 'telnet') void telnet?.write(bytes).catch(() => undefined);
		else void chain?.last?.write(bytes).catch(() => undefined);
	}

	// ---- Command history (lib/history.svelte.ts) ----------------------------
	// With the app's history on (Settings > Sessions > History), commands
	// typed here are found as the app's recorder finds them and listed in
	// the picker for as long as the page is unlocked.
	let capture: WebCommandCapture | null = null;
	let captureTimer: ReturnType<typeof setInterval> | undefined;
	const captureText = new TextDecoder();
	let history: ReturnType<typeof beginHistory> = null;
	let showPicker = $state(false);
	const SERVER_TTL = 60_000;
	let serverCache: { at: number; list: ServerCommand[] } | null = null;

	function startCapture(mask: string[]) {
		if (capture) return;
		history = beginHistory(prefs, kind === 'ssh' && !afterLogin, session.history);
		if (!history) return;
		const saved = savedLogin(session, found.credentials, found.folders);
		try {
			const secrets = [...mask, saved.password, saved.passphrase].filter((s): s is string => !!s);
			capture = new WebCommandCapture(secrets, prefs.historyPatterns, history.sync);
			history.signal.addEventListener('abort', stopCapture, { once: true });
		} catch {
			stopCapture();
			return;
		}
		captureTimer = setInterval(() => capture && foundEvents(capture.tick(Date.now())), 1000);
	}

	function stopCapture() {
		history?.signal.removeEventListener('abort', stopCapture);
		history?.close();
		history = null;
		releaseCapture();
	}

	function releaseCapture() {
		clearInterval(captureTimer);
		if (!capture) return;
		capture.free();
		capture = null;
	}

	function foundEvents(json: string) {
		let events: { kind: 'command' | 'exit'; at?: number; text?: string; redacted?: boolean; confirmed?: boolean; code?: number }[] = [];
		try {
			events = JSON.parse(json);
		} catch {
			return;
		}
		for (const e of events) {
			if (e.kind === 'exit' && typeof e.code === 'number') history?.exit(e.code);
			else if (e.kind === 'command' && e.text && typeof e.redacted === 'boolean')
				history?.command({ confirmed: e.confirmed === true, redacted: e.redacted, text: e.text, at: e.at ?? Date.now(), sessionId: session.id ?? null, name: session.name ?? '', host: session.host ?? '' });
		}
	}

	/** The server's own shell history (SSH), kept a minute so reopening is instant. */
	function loadServer(): Promise<ServerCommand[]> {
		const ssh = chain?.last;
		if (kind !== 'ssh' || !ssh || !prefs.pickerServer) return Promise.resolve([]);
		if (serverCache && Date.now() - serverCache.at < SERVER_TTL) return Promise.resolve(serverCache.list);
		const stop = new Promise<string>((resolve) => setTimeout(() => resolve('timeout'), 8000));
		return ssh.serverHistory(prefs.historyPatterns, stop).then((json: string) => {
			const list = JSON.parse(json) as ServerCommand[];
			serverCache = { at: Date.now(), list };
			return list;
		});
	}

	/**
	 * A command from the picker into this terminal only: history is one
	 * session's, so it never goes to the other broadcast terminals (a
	 * snippet does). Pasted as it was; several lines only as one paste.
	 */
	function recallCommand(command: string, run: boolean) {
		sharePaste('', () => term?.paste(command));
		if (run) send('\r');
		term?.focus();
	}

		function closePicker() {
		showPicker = false;
		term?.focus();
	}

	// ---- Broadcast input (#lib/terminal/broadcast, as the app) ------------
	// What xterm hands on is passed to the other chosen terminals only when
	// the person typed or pasted it, never a mouse report or an answer to
	// the program.
	let pasting = false;
	/** Paste text already went to the others as text: hold back its encoded form. */
	let pasteShared = false;
	let userInputAt = -Infinity;
	const markUserInput = () => (userInputAt = performance.now());

	function isTyped(data: string): boolean {
		return pasting || (performance.now() - userInputAt < TYPED_WINDOW_MS && !isTerminalReply(data));
	}

	function typedIn(data: string) {
		const typed = !pasteShared && isTyped(data);
		send(data);
		if (typed && tabId) broadcastTyped(tabId, data);
	}

	/**
	 * Pasted text goes to the others as text, so each terminal encodes it
	 * for its own paste mode (bracketed or not), not as this one did.
	 * xterm hands the paste on synchronously, inside the same event.
	 */
	function sharePaste(text: string, local: () => void) {
		if (tabId && text) broadcastPaste(tabId, text);
		pasteShared = true;
		try {
			local();
		} finally {
			pasteShared = false;
		}
	}

	function onPasteEvent(e: ClipboardEvent) {
		markUserInput();
		const text = e.clipboardData?.getData('text/plain') ?? '';
		if (!tabId || !text) return;
		broadcastPaste(tabId, text);
		// xterm's own paste listener (on its textarea) runs after this one.
		pasteShared = true;
		queueMicrotask(() => (pasteShared = false));
	}

	function writeKey(seq: string) {
		const bytes = encoder.encode(seq);
		if (capture) foundEvents(capture.input(Date.now(), bytes));
		if (kind === 'telnet') void telnet?.write(bytes).catch(() => undefined);
		else void chain?.last?.write(bytes).catch(() => undefined);
	}

	function joinBroadcast() {
		if (!tabId || !termEl) return;
		for (const type of ['keydown', 'keypress', 'beforeinput', 'input', 'compositionend']) {
			termEl.addEventListener(type, markUserInput, { capture: true });
		}
		termEl.addEventListener('paste', onPasteEvent, { capture: true });
		registerTerminal(tabId, {
			typed: send,
			key: writeKey,
			paste: (text) => sharePaste('', () => term?.paste(text)),
		});
	}

	/** Others in the broadcast with this tab (0: not in it, or alone). */
	const broadcastOthers = $derived.by(() => {
		const ids = broadcastTargets();
		return tabId && ids.includes(tabId) ? ids.length - 1 : 0;
	});
	const inBroadcast = $derived(!!tabId && broadcastTargets().includes(tabId));

	/** A snippet into the terminal; `run` presses Enter after it. */
	function pickSnippet(command: string, run: boolean) {
		showSnippets = false;
		sharePaste(command, () => term?.paste(command));
		if (run) {
			pasting = true;
			try {
				typedIn('\r');
			} finally {
				pasting = false;
			}
		}
		term?.focus();
	}

	/** Bytes from the key row, as typed (no modifiers left to apply). */
	function sendKey(seq: string) {
		writeKey(seq);
		if (tabId) broadcastKey(tabId, seq);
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
		const display = await rdpDisplay();
		const start = await routeStep(signal, target, (stop) =>
			beginRdp(
				tcp,
				session.host ?? '',
				{ username: saved.username ?? '', password: rdpPassword, domain: saved.domain ?? session.domain ?? '' },
				width,
				height,
				session.rdp && typeof session.rdp === 'object' ? session.rdp : undefined,
				stop,
				display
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

	/** How an RDP desktop's picture comes, as in the app: the graphics
	 *  pipeline when the setting says (always for GNOME, which serves only
	 *  clients that offer it), its H.264 decoded by the browser when it can. */
	async function rdpDisplay() {
		const gfx = forceGfx || prefs.rdpGraphicsPipeline || session.detected_os === 'gnome';
		return { gfx, thinClient: !prefs.rdpNewGraphicsFormats, h264: gfx && (await h264Supported()) ? createH264() : null };
	}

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
		if (consoleOf) {
			// Proxmox's own console: its ticket's password, never the session's.
			const ticket = { username: '', password: consolePassword, privatePath: true };
			return routeStep(signal, target, (stop) => startVnc(conn, ticket, screen, keysymForEvent, stop), DESKTOP_LOGIN_SECONDS);
		}
		const saved = desktopLogin ?? savedLogin(session, found.credentials, found.folders);
		login = { username: saved.username };
		const vncLogin = { username: saved.username ?? '', password: saved.password ?? '', privatePath: privateWay() };
		return routeStep(signal, target, (stop) => startVnc(conn, vncLogin, screen, keysymForEvent, stop), DESKTOP_LOGIN_SECONDS);
	}

	async function desktopFailed(e: unknown) {
		if (e instanceof DesktopLoginError && !consoleOf) {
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
			routePlan = planRoute(found, lookup, { replaceWireguard: true });
			await connect(lastAgent);
			return;
		}
		if (!(await retryWithGfx(e))) fail(e);
	}

	function desktopClosed(error: string | null) {
		desktopEnded = error ? t('web.ssh_error_connect', { reason: error }) : t('web.ssh_closed');
	}

	/** This tab's SFTP, opened on first use and shared by both sides of
	 *  its file manager and other tabs' file managers. */
	function openOwnSftp(): Promise<WebSftp> {
		const last = chain?.last;
		if (!last) return Promise.reject(new Error(t('web.ssh_closed')));
		sftpOpening ??= last.openSftp().then(
			(opened) => (sftp = opened),
			(e) => {
				sftpOpening = null;
				throw e;
			}
		);
		return sftpOpening;
	}

	/** Who this tab is logged in as, for the file manager. */
	function sftpAccount(): string {
		return `${login.username}@${target}`;
	}

	/** Other tabs' file managers can show this server. */
	function offerFiles() {
		if (tabId) registerSource(tabId, { id: tabId, label: session.name || target, account: sftpAccount(), open: openOwnSftp });
	}

	function toggleFiles() {
		showFiles = !showFiles;
		if (showFiles) filesFocus++;
		else void tick().then(() => term?.focus());
	}

	async function shutdown() {
		gone = true;
		stopCapture();
		monitorSsh = null;
		// Ends a step still waiting on the network; it drops its connection.
		connecting?.abort();
		connecting = null;
		// HTTPS logins end while the route is still open: a controller's
		// logout is a request of its own (bounded by a few seconds).
		if (httpsSession) await unregisterHttps(httpsKey);
		httpsAbort?.abort();
		httpsAbort = null;
		if (answer) {
			const done = answer;
			answer = null;
			done(step === 'hostkey' ? false : null);
		}
		rdpStart?.free();
		rdpStart = null;
		vncStart?.free();
		vncStart = null;
		// A closed terminal already unregistered on exit. Its replacement
		// can now own the same tab's registrations.
		if (tabId && step !== 'closed') registerSource(tabId, null);
		const opened = sftp;
		sftp = null;
		sftpOpening = null;
		await opened?.close().catch(() => undefined);
		opened?.free();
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
		undoMouse?.();
		if (tabId && step !== 'closed') registerTerminal(tabId, null);
		stopCapture();
		clearInterval(logTimer);
		if (gutterFrame) cancelAnimationFrame(gutterFrame);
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
		{#if split?.inSplit}
			<button class="icon" onclick={split.onremove} title={t('split.remove')} aria-label={t('split.remove')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 10l6 6M15 10l-6 6" /></svg>
			</button>
			<button class="icon" onclick={split.onunsplit} title={t('split.unsplit')} aria-label={t('split.unsplit')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /></svg>
			</button>
		{/if}
		{#if split}
			<button class="icon" onclick={() => split.onsplit('right')} disabled={!split.can} title={split.can ? t('split.right') : t('split.need_second')} aria-label={t('split.right')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M12 4v16" /></svg>
			</button>
			<button class="icon" onclick={() => split.onsplit('down')} disabled={!split.can} title={split.can ? t('split.down') : t('split.need_second')} aria-label={t('split.down')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M3 12h18" /></svg>
			</button>
		{/if}
		{#if step === 'terminal' && tabId}
			<button class="icon" class:on={inBroadcast} class:live={broadcastOthers > 0} onclick={() => toggleBroadcast(tabId)} aria-pressed={inBroadcast} title={t('broadcast.tab_toggle')} aria-label={t('broadcast.tab_toggle')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={BROADCAST_ICON} /></svg>
			</button>
		{/if}
		{#if step === 'terminal' && prefs.picker !== 'off'}
			<button class="icon" class:on={showPicker} onclick={() => (showPicker = true)} aria-haspopup="dialog" title={`${t('history.picker_title')} (Ctrl+Shift+R)`} aria-label={t('history.picker_title')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 3-6.7L3 8" /><path d="M3 3v5h5" /><path d="M12 7v5l3 2" /></svg>
			</button>
		{/if}
		{#if step === 'terminal' || step === 'closed'}
			<button class="icon" class:on={!!finding} onclick={() => (finding ? closeFind() : openFind())} aria-pressed={!!finding} title={`${t('termbar.find')} (Ctrl+Shift+F)`} aria-label={t('termbar.find')}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg>
			</button>
			{#if gutterEnabled}
				<button class="icon" class:on={gutterOn} onclick={toggleGutter} aria-pressed={gutterOn} title={gutterOn ? t('terminal.gutter_hide') : t('terminal.gutter_show')} aria-label={gutterOn ? t('terminal.gutter_hide') : t('terminal.gutter_show')}>
					<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 6h2M4 12h2M4 18h2M10 6h10M10 12h10M10 18h10" /></svg>
				</button>
			{/if}
			<span class="anchor">
				<button class="icon" class:on={logState === 'on'} class:paused={logState === 'paused'} onclick={() => (logMenu = !logMenu)} aria-haspopup="menu" aria-expanded={logMenu} title={log ? logStatus : t('web.log_button')} aria-label={t('web.log_button')}>
					<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3H6v18h12V7z" /><path d="M14 3v4h4M9 12h6M9 16h6" /></svg>
					{#if logState === 'on'}<span class="dot" aria-hidden="true"></span>{/if}
				</button>
				{#if logMenu}
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<div class="menu" role="menu" tabindex="-1" onkeydown={(e) => e.key === 'Escape' && (logMenu = false)}>
						{#if log}
							<p class="muted small">{logStatus}</p>
							<button role="menuitem" onclick={viewLog}>{t('logviewer.open_tab_log')}</button>
							<button role="menuitem" onclick={saveLog}>{t('web.log_save')}</button>
							{#if logState === 'on'}
								<button role="menuitem" onclick={() => logAction('pause')}>{t('history.log_pause')}</button>
							{:else if logState === 'paused'}
								<button role="menuitem" onclick={() => logAction('resume')}>{t('history.log_resume')}</button>
							{/if}
							{#if logState !== 'stopped'}
								<button role="menuitem" onclick={() => logAction('stop')}>{t('history.log_stop')}</button>
							{/if}
						{:else if step === 'terminal'}
							<p class="muted small">{prefs.logMode !== 'off' && prefs.logMask ? t('web.log_mask_note') : t('web.log_none')}</p>
							<button role="menuitem" onclick={() => ((logMenu = false), startLog('all'))}>{prefs.logMask ? t('web.log_start_all_unmasked') : t('web.log_start_all')}</button>
							<button role="menuitem" onclick={() => ((logMenu = false), startLog('printable'))}>{prefs.logMask ? t('web.log_start_printable_unmasked') : t('web.log_start_printable')}</button>
						{/if}
						<button role="menuitem" onclick={() => ((logMenu = false), logFile?.click())}>{t('logviewer.open_file')}</button>
						<p class="muted small note">{t('web.log_note')}</p>
					</div>
				{/if}
				<input bind:this={logFile} type="file" hidden onchange={openLogFile} />
			</span>
		{/if}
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
		{#if kind === 'ssh' && step === 'terminal'}
			<button class:on={showFiles} onclick={toggleFiles} aria-pressed={showFiles} title={`${t('web.files')} (Ctrl+Shift+S)`}>{t('web.files')}</button>
		{/if}
		{#if step === 'terminal' || step === 'files' || step === 'https' || (step === 'desktop' && !desktopEnded)}<button onclick={disconnect}>{t('web.disconnect')}</button>{/if}
	</header>

	{#if step === 'agents'}
		<div class="card">
			{#if wireguardSkipped}
				<p class="note">{t('web.route_wireguard_instead')}</p>
			{/if}
			{#if agentNotice}<p role="status">{agentNotice}</p>{/if}
			{#if agentList.length || !agentNotice}
				<p>{anyOnline ? t('web.ssh_pick_agent') : t(agentList.length ? 'route.no_link' : 'web.ssh_no_agents')}</p>
				{#each agentList as agent (agent.id)}
					<button class="agent" onclick={() => pickAgent(agent)} disabled={!agent.online}>
						<span>{agent.name}</span>
						<span class="muted">{agent.organization_name}{agent.online ? '' : ` · ${t('web.ssh_agent_offline')}`}</span>
					</button>
				{/each}
			{/if}
			{#if agentNotice || !anyOnline}
				<div class="row">
					<button onclick={() => discoverAgents('refresh')}>{t('web.retry')}</button>
					<button onclick={onclose}>{t('web.close_tab')}</button>
				</div>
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
			<input placeholder={t('web.ssh_username')} aria-label={t('web.ssh_username')} autocomplete="off" data-1p-ignore bind:value={login.username} />
			{#if login.key}
				<input type="password" placeholder={t('web.ssh_key_passphrase')} aria-label={t('web.ssh_key_passphrase')} autocomplete="off" data-1p-ignore bind:value={login.passphrase} />
			{:else}
				<input type="password" placeholder={t('web.ssh_password')} aria-label={t('web.ssh_password')} autocomplete="off" data-1p-ignore bind:value={login.password} />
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
	{#if step === 'https' && httpsSession}
		<HttpsPanel session={httpsSession} loginKey={httpsKey} title={session.name || target} {active} />
	{/if}
	{#if step === 'desktop'}
		{#key desktopKey}
			<DesktopView start={startDesktop} {active} {focusRequest} onclosed={desktopClosed} onfailed={desktopFailed} />
		{/key}
		{#if desktopEnded}
			<p class="muted closed">{desktopEnded} <button onclick={onclose}>{t('web.close_tab')}</button></p>
		{/if}
	{/if}
	{#if step === 'files'}
		<div class="files-only">
			<DualFiles {tabId} label={session.name || target} account={sftpAccount()} openOwn={openOwnSftp} focusRequest={filesFocus + focusRequest} />
		</div>
	{/if}
	{#if step === 'terminal' || step === 'closed'}
		{#if logNotice}<p class="error small">{logNotice}</p>{/if}
		{#if finding && search}
			<FindBar bind:this={findBar} {search} initial={finding.initial} onclose={closeFind} />
		{/if}
		<div class="panes">
			<div class="term-row" bind:this={termRow} style:background={termBg}>
				{#if gutterOn}
					<!-- Line numbers and times, row for row with the terminal's screen. -->
					<div
						class="gutter"
						aria-hidden="true"
						style:padding-top="{gutterTop}px"
						style:font-family={sessionTerminalOptions().fontFamily}
						style:font-size="{Math.max(8, prefs.fontSize - 2)}px"
						style:--gutter-row="{gutterRowHeight}px"
						style:color={termFg}
					>
						{#each gutterRows as row, i (i)}
							<div class="gutter-row">
								{#if prefs.lineNumbers}<span class="gutter-num" style:width="{gutterNumWidth}ch">{row.num}</span>{/if}
								{#if prefs.timestamps}<span class="gutter-time">{row.time}</span>{/if}
							</div>
						{/each}
					</div>
				{/if}
				<div class="term" bind:this={termEl}></div>
				{#if termMenu}
					{@const m = termMenu}
					<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
					<div class="term-menu-backdrop" onclick={() => menuAct(() => {})} oncontextmenu={(e) => (e.preventDefault(), menuAct(() => {}))}></div>
					<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
					<div class="term-menu" role="menu" tabindex="-1" bind:this={termMenuEl} style:left="{m.x}px" style:top="{m.y}px">
						<button role="menuitem" disabled={!m.selection} onclick={() => menuAct(() => void copySelection())}>{t('textmenu.copy')}</button>
						<button role="menuitem" onclick={() => menuAct(() => void pasteClipboard())}>{t('textmenu.paste')}</button>
						<hr />
						<button role="menuitem" onclick={() => menuAct(openFind)}><span>{t('terminal.menu_find')}</span><span class="hint">Ctrl+Shift+F</span></button>
						<button role="menuitem" onclick={() => menuAct(() => term?.selectAll())}>{t('textmenu.select_all')}</button>
						<button role="menuitem" onclick={() => menuAct(() => term?.clear())}>{t('terminal.menu_clear')}</button>
					</div>
				{/if}
			</div>
			{#if step === 'closed'}
				<div class="reconnect-overlay">
					<div class="card reconnect-card">
						<strong role="status">{t(cleanExit ? 'terminal.session_ended' : 'terminal.connection_lost')}</strong>
						{#if message}<p>{message}</p>{/if}
						{#if reconnectError}<p role="alert" class="error">{reconnectError}</p>{/if}
						<button class="primary" bind:this={reconnectButton} onclick={() => { reconnecting = true; stopCapture(); onreconnect(lastAgent, agentName); }}>{t('terminal.reconnect')}</button>
						<button onclick={() => { gone = true; stopCapture(); onclose(); }}>{t('web.close_tab')}</button>
						{#if cleanExit}
							<label>
								<input type="checkbox" checked={prefs.closeTabOnExit} disabled={savingExit}
									onchange={(e) => saveExitPreference(e.currentTarget)} />
								{t('terminal.always_close_tab')}
							</label>
						{/if}
					</div>
				</div>
			{/if}
			{#if showFiles && step === 'terminal'}
				<div class="files-full">
					<DualFiles {tabId} label={session.name || target} account={sftpAccount()} openOwn={openOwnSftp} focusRequest={filesFocus + focusRequest} onterminal={toggleFiles} />
				</div>
			{/if}
		</div>
		{#if step === 'terminal' && keyRow && showKeys}
			<KeyBar bind:held appCursor={() => term?.modes.applicationCursorKeysMode ?? false} send={sendKey} />
		{/if}
		{#if kind === 'ssh' && !afterLogin && !consoleOf && !showFiles}
			<MonitoringBar ssh={monitorSsh} enabled={monitoring} routerOS={os === 'mikrotik' || os === 'routeros'}
				title={session.name || target} username={login.username} closed={step === 'closed'} />
		{/if}
	{/if}
</section>

{#if showPicker && step === 'terminal'}
	<CommandPicker
		sessionId={session.id ?? null}
		sessionName={session.name ?? ''}
		loadServer={kind === 'ssh' && prefs.pickerServer ? loadServer : undefined}
		onpick={(command, run) => ((showPicker = false), recallCommand(command, run))}
		wholePaste={() => !!term?.modes.bracketedPasteMode}
		onclose={closePicker}
	/>
{/if}

{#if viewing}
	<LogViewer log={viewing} theme={found.raw.terminal_theme} onclose={() => ((viewing = null), term?.focus())} />
{/if}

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
		position: relative;
	}
	.term-row {
		flex: 1;
		min-width: 0;
		display: flex;
		border-radius: 8px;
		overflow: hidden;
	}
	.term {
		flex: 1;
		min-width: 0;
		padding: 6px;
	}
	/* Line numbers and times: dim, out of the way of a selection. */
	.gutter {
		flex: none;
		overflow: hidden;
		padding-left: 8px;
		opacity: 0.45;
		user-select: none;
		pointer-events: none;
		font-variant-numeric: tabular-nums;
		border-right: 1px solid color-mix(in srgb, currentColor 25%, transparent);
	}
	.gutter-row {
		display: flex;
		gap: 1ch;
		height: var(--gutter-row);
		line-height: var(--gutter-row);
		padding-right: 6px;
		white-space: pre;
	}
	.gutter-num {
		display: inline-block;
		text-align: right;
	}
	.gutter-time {
		display: inline-block;
		width: 8ch;
	}
	button.icon {
		position: relative;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		padding: 5px 8px;
	}
	button.icon.live {
		border-color: var(--color-warning);
		background: color-mix(in srgb, var(--color-warning) 22%, var(--bg-3));
	}
	button.icon:disabled {
		opacity: 0.45;
		cursor: default;
	}
	button.icon.paused {
		border-color: var(--color-warning);
	}
	.dot {
		position: absolute;
		top: 3px;
		right: 3px;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--danger);
	}
	.menu {
		position: absolute;
		right: 0;
		top: calc(100% + 4px);
		z-index: 20;
		min-width: 230px;
		max-width: min(320px, 90vw);
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 6px;
		display: flex;
		flex-direction: column;
		gap: 4px;
		box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
	}
	.menu button {
		text-align: left;
		border: none;
		background: none;
		padding: 6px 8px;
	}
	.menu button:hover {
		background: var(--bg-3);
	}
	.menu p {
		margin: 2px 8px;
	}
	.small {
		font-size: 12px;
	}
	.note {
		border-top: 1px solid var(--border);
		padding-top: 6px;
	}
	/* The file manager over the terminal, which stays as it is behind it. */
	.files-full {
		position: absolute;
		inset: 0;
		z-index: 2;
		background: var(--bg);
	}
	.files-only {
		flex: 1;
		min-height: 0;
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
	.reconnect-overlay {
		position: absolute;
		inset: 0;
		z-index: 3;
		display: grid;
		place-items: center;
		overflow: auto;
		background: rgb(0 0 0 / 35%);
		pointer-events: none;
	}
	.reconnect-card {
		align-items: center;
		text-align: center;
		overflow-wrap: anywhere;
		min-width: 0;
		max-height: 100%;
		overflow: auto;
		pointer-events: auto;
	}
	.closed {
		margin: 0;
	}

	.term-menu-backdrop {
		position: fixed;
		inset: 0;
		z-index: 60;
	}
	.term-menu {
		position: fixed;
		z-index: 61;
		min-width: 190px;
		padding: 4px;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35);
		display: flex;
		flex-direction: column;
	}
	.term-menu button {
		display: flex;
		justify-content: space-between;
		gap: 16px;
		text-align: left;
		background: none;
		border: none;
		border-radius: 5px;
		padding: 6px 10px;
		color: var(--text);
		font: inherit;
		cursor: pointer;
	}
	.term-menu button:hover:not(:disabled),
	.term-menu button:focus-visible {
		background: var(--bg-3);
	}
	.term-menu button:disabled {
		opacity: 0.45;
		cursor: default;
	}
	.term-menu .hint {
		color: var(--text-2);
		font-size: 12px;
	}
	.term-menu hr {
		border: none;
		border-top: 1px solid var(--border);
		margin: 4px 2px;
	}
</style>
