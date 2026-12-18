// A session's way to its server in the web app: a Reacher Link agent, then
// any SOCKS/HTTP proxies and SSH jump hosts (saved SSH sessions or typed-in
// ones) from its "Connect through" and its own jump hosts, then the server.
// WireGuard tunnels can't run in a browser: a route that starts with one
// goes through a Reacher Link agent the person picks instead.

import { appliedCredential } from './ssh-credential';
import { server } from './auth';
import { keepPassphrase, keptPassphrase } from './unlocked-keys';
import {
	checkHostKey,
	connectTcp,
	hostPort,
	savedLogin,
	SshError,
	trustHostKey,
	wasmError,
	WebSsh,
	WebTcp,
	type Login
} from './ssh';

/** How deep saved SSH sessions may lead through each other (as in the app). */
const MAX_DEPTH = 6;

/** A saved session with the credentials of its vault. */
export interface Found {
	raw: Record<string, any>;
	credentials: Map<string, Record<string, any>>;
	/** Its vault's folders by id (as saved), for a folder's credential. */
	folders?: Map<string, Record<string, any>>;
}

export type Lookup = (id: string) => Found | undefined;

/** One SSH server on the way. */
export interface Hop {
	/** For the page: the session's name, or user@host:port. */
	label: string;
	host: string;
	port: number;
	login: Login;
	/** The saved session, for its saved host keys. */
	session: Record<string, any> | null;
}

/** A SOCKS5, SOCKS4 or HTTP CONNECT proxy on the way. */
export interface ProxyHop {
	/** For the page: the type and where it is. */
	label: string;
	proxy: { type: string; host: string; port: number; username?: string; password?: string };
}

export type Way = Hop | ProxyHop;

export function isProxy(way: Way): way is ProxyHop {
	return 'proxy' in way;
}

export interface Plan {
	/** The agent the route starts with; null: the person picks one. */
	agent: { id: string; name: string } | null;
	/** The route starts with a WireGuard tunnel, which a browser can't
	 *  open: left out, and a Reacher Link agent the person picks takes
	 *  its place (the rest of the route stays). */
	wireguardSkipped?: boolean;
	/** Whether a starting WireGuard tunnel may be left out (the caller asks
	 *  for an agent and says why); otherwise such a route is refused. */
	replaceWireguard?: boolean;
	/** SSH servers and proxies, in order. */
	hops: Way[];
	host: string;
	port: number;
}

const DEFAULT_PORTS: Record<string, number> = { ssh: 22, telnet: 23, vnc: 5900, rdp: 3389, proxmox: 8006, bmc: 443, k8s: 443 };
/** The port each MQTT transport usually listens on (the app's MQTT_PORTS). */
const MQTT_PORTS: Record<string, number> = { tcp: 1883, tls: 8883, ws: 80, wss: 443 };

/** A saved session's port, or its kind's usual one. */
export function defaultPort(s: Record<string, any>): number {
	const own = Number(s.port) || 0;
	if (own) return own;
	const kind = s.kind ?? 'ssh';
	if (kind === 's3') return s.s3?.http ? 80 : 443;
	if (kind === 'mqtt') return MQTT_PORTS[String(s.mqtt?.transport ?? 'tcp').toLowerCase()] ?? 1883;
	return DEFAULT_PORTS[kind] || 22;
}

// Browser SSH cannot sign with a desktop agent. Refuse before any
// connection or credential prompt, including saved sessions used as hops.
function checkAgentKey({ raw, credentials, folders }: Found): void {
	const applied = appliedCredential(raw, credentials, folders);
	const auth = applied.auth ?? applied.credential?.auth_method ?? raw.auth_method;
	if (raw.ssh_options?.agent_key != null || auth?.agent_key != null) throw new SshError('web.ssh_pinned_desktop');
}

function unsupported(): never {
	throw new SshError('web.ssh_route_unsupported');
}

const PROXY_TYPES = new Set(['socks5', 'socks4', 'http']);

/** A proxy step (or an SSH session's older proxy), as the app saves it. */
function proxyHop(p: Record<string, any>): ProxyHop {
	const type = String(p.proxy_type ?? '').toLowerCase();
	const port = Number(p.port);
	if (!PROXY_TYPES.has(type) || !p.host || !port) unsupported();
	const label = `${type === 'http' ? 'HTTP' : type.toUpperCase()} ${hostPort(String(p.host), port)}`;
	const username = typeof p.username === 'string' && p.username ? p.username : undefined;
	const password = typeof p.password === 'string' ? p.password : undefined;
	// A password manager entry is the app's to fetch.
	if (p.password_ref && !password) throw new SshError('web.route_proxy_password_manager', { proxy: label });
	return { label, proxy: { type, host: String(p.host), port, username, password } };
}

/** An SSH session's proxy from before Connect through: used without jump hosts only (as in the app). */
function olderProxy(s: Record<string, any>): ProxyHop[] {
	const jumps = Array.isArray(s.jump_chain) ? s.jump_chain.filter((j: any) => j?.host) : [];
	return !Array.isArray(s.route) && jumps.length === 0 && s.proxy?.host ? [proxyHop(s.proxy)] : [];
}

function jumpHop(j: Record<string, any>, credentials: Map<string, Record<string, any>>): Hop {
	const port = Number(j.port) || 22;
	checkAgentKey({ raw: j, credentials });
	const login = savedLogin(j, credentials);
	return { label: `${login.username ? `${login.username}@` : ''}${hostPort(j.host, port)}`, host: j.host, port, login, session: null };
}

/** The hops of a saved SSH session used as a step: its jump hosts, then itself. */
function sessionHops(found: Found): Hop[] {
	const s = found.raw;
	checkAgentKey(found);
	const out: Hop[] = [];
	for (const j of Array.isArray(s.jump_chain) ? s.jump_chain : []) {
		if (j?.host) out.push(jumpHop(j, found.credentials));
	}
	const port = Number(s.port) || 22;
	out.push({ label: s.name || hostPort(s.host, port), host: s.host, port, login: savedLogin(s, found.credentials, found.folders), session: s });
	return out;
}

function expand(session: Record<string, any>, lookup: Lookup, depth: number, plan: Plan): void {
	if (depth > MAX_DEPTH) throw new SshError('web.route_too_deep');
	const steps: any[] = Array.isArray(session.route) ? session.route : [];
	// Only at the very start of the whole route can an agent stand in for
	// the tunnel (the app allows WireGuard as the first step only).
	const atStart = () => !plan.agent && plan.hops.length === 0;
	if (!Array.isArray(session.route) && session.wireguard_id) {
		if (!atStart() || !plan.replaceWireguard) unsupported();
		plan.wireguardSkipped = true;
	}
	steps.forEach((step, i) => {
		switch (step?.type) {
			case 'wireguard':
				if (i !== 0 || !atStart() || !plan.replaceWireguard) unsupported();
				plan.wireguardSkipped = true;
				break;
			case 'link': {
				if (i !== 0 || plan.agent || plan.hops.length > 0 || plan.wireguardSkipped) unsupported();
				let origin = '';
				try {
					origin = new URL(step.server).origin;
				} catch {
					/* compared below */
				}
				if (origin !== new URL(server()).origin) throw new SshError('web.ssh_other_server');
				plan.agent = { id: step.agent, name: step.name || '' };
				break;
			}
			case 'ssh': {
				const found = lookup(step.session_id);
				if (!found) throw new SshError('web.route_missing_session');
				const first = plan.hops.length === 0 && !plan.agent;
				// The first saved session goes by its own route, the others
				// through the steps before them (as in the app).
				if (first && Array.isArray(found.raw.route) && found.raw.route.length > 0) expand({ ...found.raw, jump_chain: [] }, lookup, depth + 1, plan);
				if (first) plan.hops.push(...olderProxy(found.raw));
				plan.hops.push(...sessionHops(found));
				break;
			}
			case 'jump':
				plan.hops.push(jumpHop(step, new Map()));
				break;
			case 'proxy':
				plan.hops.push(proxyHop(step));
				break;
			default:
				unsupported();
		}
	});
}

/** The way to a saved session's server. With `replaceWireguard`, a route
 *  that starts with a WireGuard tunnel leaves it out (`wireguardSkipped`):
 *  the caller must then have the person pick the agent, knowing why. */
export function plan(found: Found, lookup: Lookup, options: { replaceWireguard?: boolean } = {}): Plan {
	const s = found.raw;
	const kind = s.kind ?? 'ssh';
	if (kind === 'ssh') checkAgentKey(found);
	const out: Plan = { agent: null, hops: [], host: s.host ?? '', port: defaultPort(s), replaceWireguard: !!options.replaceWireguard };
	expand(s, lookup, 0, out);
	if (kind === 'ssh') {
		out.hops.push(...olderProxy(s));
		for (const j of Array.isArray(s.jump_chain) ? s.jump_chain : []) {
			if (j?.host) out.hops.push(jumpHop(j, found.credentials));
		}
	}
	return out;
}

/** What the page asks the person on the way. */
export interface Prompts {
	/** Offer the successful login to the terminal scrubber before discarding it. */
	maskLogin?(hop: Hop, secret: string): void;
	/** Connecting to (or through) `label`. */
	progress(label: string): void;
	/** A new or changed host key: true to go on (a new key is then trusted). */
	hostKey(hop: Hop, key: { algorithm: string; fingerprint: string }, check: 'new' | 'changed'): Promise<boolean>;
	/** The login failed or is missing: what to try, or null to give up. */
	login(hop: Hop, login: Login, failed: string): Promise<Login | null>;
}

export class Cancelled extends Error {
	constructor() {
		super('cancelled');
	}
}

/** How long one step on the way may take to answer (as the app gives a proxy). */
const STEP_SECONDS = 20;

/**
 * Run one network step on the way (`label` names it for a message). The
 * WebAssembly side gets a promise that says "timeout" after `seconds`
 * or "cancelled" once `signal` aborts (the tab closed); it then drops the
 * step and its connection. A timeout becomes an error naming the step, a
 * cancel `Cancelled`; other failures come back as they are.
 */
export async function step<T>(signal: AbortSignal, label: string, run: (stop: Promise<string>) => Promise<T>, seconds = STEP_SECONDS): Promise<T> {
	if (signal.aborted) throw new Cancelled();
	let timer: ReturnType<typeof setTimeout> | undefined;
	let onAbort = () => {};
	const stop = new Promise<string>((resolve) => {
		timer = setTimeout(() => resolve('timeout'), seconds * 1000);
		onAbort = () => resolve('cancelled');
		signal.addEventListener('abort', onAbort, { once: true });
	});
	try {
		return await run(stop);
	} catch (e) {
		const message = e instanceof Error ? e.message : String(e);
		if (signal.aborted || message === 'stopped:cancelled') throw new Cancelled();
		if (message === 'stopped:timeout') throw new SshError('web.route_timeout', { host: label, seconds: String(seconds) });
		throw e;
	} finally {
		clearTimeout(timer);
		signal.removeEventListener('abort', onAbort);
	}
}

/** Open SSH connections, last first when closing. */
export class Chain {
	readonly hops: WebSsh[] = [];

	get last(): WebSsh | null {
		return this.hops[this.hops.length - 1] ?? null;
	}

	async close(): Promise<void> {
		for (const ssh of [...this.hops].reverse()) {
			await ssh.close().catch(() => undefined);
		}
		for (const ssh of this.hops.splice(0)) ssh.free();
	}
}

async function verify(ssh: WebSsh, hop: Hop, prompts: Prompts): Promise<void> {
	const key = ssh.hostKey();
	if (!key) throw new SshError('web.ssh_error_connect', { reason: 'no host key' });
	const target = hostPort(hop.host, hop.port);
	const check = await checkHostKey(hop.session, target, key);
	if (check === 'known') return;
	if (!(await prompts.hostKey(hop, key, check))) throw new Cancelled();
	if (check === 'new') await trustHostKey(target, key.fingerprint);
}

async function logIn(ssh: WebSsh, hop: Hop, prompts: Prompts, unreadable: string, failed: string): Promise<void> {
	let login = hop.login;
	let reason = '';
	/** The login came from the person just now (not the saved one). */
	let typed = false;
	if (!login.username || !(login.password || login.key)) {
		const asked = await prompts.login(hop, login, '');
		if (!asked) throw new Cancelled();
		login = asked;
		typed = true;
	}
	for (;;) {
		try {
			// A passphrase kept for this key (Unlock credential keys at
			// start) was checked against it, so it goes before a saved one,
			// which can be out of date; one typed at this connect goes first.
			const kept = login.key ? keptPassphrase(login.key) : undefined;
			const passphrase = login.key ? (typed ? login.passphrase || kept : kept || login.passphrase) : undefined;
			const ok = login.key
				? await ssh.authKey(login.username, login.key, passphrase)
				: await ssh.authPassword(login.username, login.password ?? '');
			if (ok) {
				if (login.key) keepPassphrase(login.key, passphrase);
				const secret = login.key ? passphrase : login.password;
				if (secret) prompts.maskLogin?.(hop, secret);
				hop.login = { username: login.username };
				return;
			}
			reason = failed;
		} catch (e) {
			const text = e instanceof Error ? e.message : String(e);
			if (text !== 'key_unreadable') throw wasmError(e);
			reason = unreadable;
		}
		const asked = await prompts.login(hop, login, reason);
		if (!asked) throw new Cancelled();
		login = asked;
		typed = true;
	}
}

export interface LoginMessages {
	unreadable: string;
	failed: string;
}

/**
 * Connect, logged in, to every SSH server on the way, through the proxies
 * between them; for an SSH session the last is the server itself (`target`
 * true). Returns the chain, and for any other session a byte connection to
 * its server (or, with `tcp` false, a way to open as many as it needs:
 * HTTPS sessions).
 */
export async function open(
	p: Plan,
	agent: string,
	target: Hop | null,
	prompts: Prompts,
	messages: LoginMessages,
	signal: AbortSignal,
	tcp_ = true
): Promise<{ chain: Chain; tcp: WebTcp | null; dial: ((host?: string) => Promise<WebTcp>) | null }> {
	const chain = new Chain();
	const ways: Way[] = target ? [...p.hops, target] : p.hops;
	/** Proxies since the last SSH server (or the agent). */
	let proxies: ProxyHop[] = [];

	/** A byte connection to host:port from where the route has got to. */
	async function reach(host: string, port: number, proxies: ProxyHop[]): Promise<WebTcp> {
		const first = proxies[0] ? { ...proxies[0].proxy, label: proxies[0].label } : { host, port, label: hostPort(host, port) };
		const via = chain.last;
		let tcp: WebTcp = await step(signal, first.label, async (stop) => {
			try {
				return via ? await WebTcp.through(via, first.host, first.port, stop) : await connectTcp(agent, first.host, first.port, stop);
			} catch (e) {
				if (e instanceof Error && e.message.startsWith('stopped:')) throw e;
				throw wasmError(e);
			}
		});
		for (const [i, hop] of proxies.entries()) {
			const next = proxies[i + 1]?.proxy ?? { host, port };
			prompts.progress(hop.label);
			const asked: WebTcp = tcp;
			tcp = await step(signal, hop.label, async (stop) => {
				try {
					return await WebTcp.proxy(asked, hop.proxy.type, hop.proxy.username, hop.proxy.password, next.host, next.port, stop);
				} catch (e) {
					const reason = e instanceof Error ? e.message : String(e);
					if (reason.startsWith('stopped:')) throw e;
					throw new SshError('web.route_proxy_failed', { proxy: hop.label, reason });
				}
			});
		}
		return tcp;
	}

	try {
		for (const way of ways) {
			if (isProxy(way)) {
				proxies.push(way);
				continue;
			}
			prompts.progress(way.label);
			const tcp = await reach(way.host, way.port, proxies);
			proxies = [];
			if (signal.aborted) {
				tcp.free();
				throw new Cancelled();
			}
			const ssh: WebSsh = await step(signal, way.label, async (stop) => {
				try {
					return await WebSsh.over(tcp, stop);
				} catch (e) {
					if (e instanceof Error && e.message.startsWith('stopped:')) throw e;
					throw wasmError(e);
				}
			});
			chain.hops.push(ssh);
			await verify(ssh, way, prompts);
			if (signal.aborted) throw new Cancelled();
			await logIn(ssh, way, prompts, messages.unreadable, messages.failed);
			if (signal.aborted) throw new Cancelled();
		}
		let tcp: WebTcp | null = null;
		let dial: ((host?: string) => Promise<WebTcp>) | null = null;
		if (!target && !tcp_) {
			const last = proxies;
			// Another host than the session's: an S3 bucket's own name.
			dial = (host?: string) => reach(host || p.host, p.port, last);
		} else if (!target) {
			prompts.progress(hostPort(p.host, p.port));
			tcp = await reach(p.host, p.port, proxies);
			if (signal.aborted) {
				tcp.free();
				throw new Cancelled();
			}
		}
		return { chain, tcp, dial };
	} catch (e) {
		await chain.close();
		throw e;
	}
}
