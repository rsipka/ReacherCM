// HTTPS sessions in the web app: Proxmox and server management (Redfish).
// The app's own pages for them run here unchanged (see ../desk/); their
// commands come to `webInvoke`, which runs the app's own Rust code for them
// as WebAssembly (src-tauri/crates/web-ssh: WebProxmox, WebBmc) over
// connections this page opens through the session's route.

import { t } from '../../../src/lib/i18n';
import { savedLogin, wasm, WebBmc, WebProxmox, type WebTcp } from './ssh';
import * as store from './store';
import type { Found } from './route';

export type HttpsKind = 'proxmox' | 'bmc';

/** An open session tab: its saved session and how to reach its server. */
export interface HttpsSession {
	kind: HttpsKind;
	found: Found;
	/** A new connection to the server, through the session's route. */
	opener: () => Promise<WebTcp>;
}

// Everything here is keyed by the page's tab (`tabKey`), never by the saved
// session alone: two tabs of one session keep their own logins, closing one
// leaves the other's alone, and a console goes through the tab it came from.
const sessions = new Map<string, HttpsSession>();
const proxmox = new Map<string, { tabKey: string; conn: WebProxmox }>();
const bmc = new Map<string, { tabKey: string; conn: WebBmc }>();

/** The key the app's pages use as their session id in one tab of the web
 *  app: the saved session's id and the tab's. */
export function tabKey(sessionId: string, tabId: string): string {
	return `${sessionId}@${tabId}`;
}

/** The saved session a tab key (or a plain session id) names. */
export function savedSessionId(key: string): string {
	const at = key.lastIndexOf('@');
	return at < 0 ? key : key.slice(0, at);
}

export function registerHttps(key: string, session: HttpsSession): void {
	sessions.set(key, session);
}

/** How long a closing tab waits for its logins to end (a controller's
 *  logout) before its route closes under them. */
const LOGOUT_MS = 4000;

const closing = new Map<string, Promise<void>>();
/** Logins still opening, by tab: a closing tab waits for them too. */
const opening = new Map<string, Set<Promise<unknown>>>();

/** Track a login while it opens, for the tab's shutdown. */
function track<T>(key: string, login: Promise<T>): Promise<T> {
	let set = opening.get(key);
	if (!set) opening.set(key, (set = new Set()));
	const mine = set;
	mine.add(login);
	const forget = () => {
		mine.delete(login);
		if (mine.size === 0 && opening.get(key) === mine) opening.delete(key);
	};
	login.then(forget, forget);
	return login;
}

/** The tab is closing or closed: a login that just opened must not stay. */
function gone(key: string): boolean {
	return closing.has(key) || !sessions.has(key);
}

/** The tab closes: its logins end first (a BMC has only a few login slots,
 *  and its logout needs the route still open), within a few seconds. Safe
 *  to call more than once: later calls wait for the same logout. */
export function unregisterHttps(key: string): Promise<void> {
	const pending = closing.get(key);
	if (pending) return pending;
	sessions.delete(key);
	const ends: Promise<void>[] = [];
	for (const [id, c] of proxmox) if (c.tabKey === key) dropProxmox(id);
	for (const [id, c] of bmc) if (c.tabKey === key) ends.push(dropBmc(id));
	// Logins still opening log themselves out when they finish (see run).
	for (const login of opening.get(key) ?? []) ends.push(login.then(() => undefined, () => undefined));
	const done = Promise.race([Promise.all(ends).then(() => undefined), new Promise<void>((r) => setTimeout(r, LOGOUT_MS))]);
	closing.set(key, done);
	void done.then(() => closing.delete(key));
	return done;
}

/** The open Proxmox login of the tab a console came from. */
export function proxmoxFor(key: string): WebProxmox | null {
	for (const c of proxmox.values()) if (c.tabKey === key) return c.conn;
	return null;
}

/** Frees a login once no call holds it (a console may still be opening). */
function release(conn: { free(): void }): void {
	try {
		conn.free();
	} catch {
		// Busy: it goes when the call ends and nothing refers to it.
	}
}

function dropProxmox(id: string): void {
	const c = proxmox.get(id);
	if (!c) return;
	proxmox.delete(id);
	c.conn.close();
	release(c.conn);
}

async function dropBmc(id: string): Promise<void> {
	const c = bmc.get(id);
	if (!c) return;
	bmc.delete(id);
	// A BMC has only a few login slots: give this one back.
	await c.conn.close().catch(() => undefined);
	release(c.conn);
}

/* ---- Certificates ---- */

/** Certificates this browser trusts, by `kind:host:port`; the session's own
 *  (trusted in the app, synced with it) count too. */
const CERTS = 'https-certs';

function port(kind: HttpsKind, raw: Record<string, any>): number {
	const p = Number(raw.port) || 0;
	if (p) return p;
	return kind === 'bmc' ? 443 : 8006;
}

function certKey(kind: HttpsKind, raw: Record<string, any>): string {
	return `${kind}:${String(raw.host ?? '').trim().toLowerCase()}:${port(kind, raw)}`;
}

async function trusted(kind: HttpsKind, raw: Record<string, any>): Promise<string[]> {
	const own: unknown = raw[kind]?.certs;
	const saved = Array.isArray(own) ? own.filter((c): c is string => typeof c === 'string') : [];
	const known = (await store.get<Record<string, string[]>>(CERTS)) ?? {};
	return [...new Set([...saved, ...(known[certKey(kind, raw)] ?? [])])];
}

async function trust(kind: HttpsKind, sessionId: string, fingerprint: string): Promise<void> {
	const s = need(sessionId);
	if (!/^([0-9A-F]{2}:){31}[0-9A-F]{2}$/i.test(fingerprint)) throw new Error('Not a certificate fingerprint');
	const known = (await store.get<Record<string, string[]>>(CERTS)) ?? {};
	const key = certKey(kind, s.found.raw);
	known[key] = [...new Set([...(known[key] ?? []), fingerprint.toUpperCase()])];
	await store.put(CERTS, known);
}

/* ---- Commands ---- */

function need(sessionId: unknown): HttpsSession {
	const s = typeof sessionId === 'string' ? sessions.get(sessionId) : undefined;
	if (!s) throw new Error(t('web.https_closed'));
	return s;
}

async function described(kind: HttpsKind, s: HttpsSession): Promise<string> {
	const raw = s.found.raw;
	const login = savedLogin(raw, s.found.credentials, s.found.folders);
	const options = raw[kind] && typeof raw[kind] === 'object' ? raw[kind] : {};
	return JSON.stringify({
		id: raw.id,
		host: String(raw.host ?? '').trim(),
		port: Number(raw.port) || 0,
		username: login.username || raw.username || '',
		password: login.password ?? '',
		realm: options.realm ?? null,
		tokenId: options.token_id ?? null,
		tokenSecret: options.token_secret ?? null,
		trusted: await trusted(kind, raw)
	});
}

const CLOSED = () => new Error(t('web.https_closed'));

/** What the app's `invoke` does for these pages; fails with a string, as
 *  the app's commands do (the pages read codes such as PVE_TFA_NEEDED). */
export async function webInvoke(command: string, args: Record<string, any>): Promise<unknown> {
	try {
		return await run(command, args);
	} catch (e) {
		throw e instanceof Error ? e.message : String(e);
	}
}

async function run(command: string, args: Record<string, any>): Promise<unknown> {
	switch (command) {
		// The app's guard against a connect finishing after its tab closed:
		// the pages here check that themselves (isCurrent).
		case 'prepare_connection':
		case 'cancel_connection':
			return undefined;

		case 'proxmox_connect': {
			const s = need(args.sessionId);
			await wasm();
			const key: string = args.sessionId;
			const conn = (await track(key, WebProxmox.connect(await described('proxmox', s), s.opener, args.password ?? undefined, args.otp ?? undefined))) as WebProxmox;
			if (gone(key)) {
				conn.close();
				release(conn);
				throw CLOSED();
			}
			dropProxmox(args.id);
			proxmox.set(args.id, { tabKey: args.sessionId, conn });
			return conn.opened();
		}
		case 'proxmox_disconnect':
			dropProxmox(args.connectionId);
			return undefined;
		case 'proxmox_console_login': {
			const c = proxmox.get(args.connectionId);
			if (!c) throw CLOSED();
			return c.conn.consoleLogin(args.password ?? undefined, args.otp ?? undefined);
		}
		case 'proxmox_session_cert_trust':
			return trust('proxmox', args.sessionId, args.fingerprint);

		case 'bmc_connect': {
			const s = need(args.sessionId);
			await wasm();
			const key: string = args.sessionId;
			// The logout of a login that finishes while its tab closes is part
			// of the login, so the closing tab waits for it (within its limit).
			const conn = await track(
				key,
				(async () => {
					const conn = (await WebBmc.connect(await described('bmc', s), s.opener, args.password ?? undefined)) as WebBmc;
					if (gone(key)) {
						await conn.close().catch(() => undefined);
						release(conn);
						throw CLOSED();
					}
					return conn;
				})()
			);
			await dropBmc(args.id);
			bmc.set(args.id, { tabKey: args.sessionId, conn });
			return conn.opened();
		}
		case 'bmc_disconnect':
			await dropBmc(args.connectionId);
			return undefined;
		case 'bmc_session_cert_trust':
			return trust('bmc', args.sessionId, args.fingerprint);
		case 'bmc_remote_console':
		case 'bmc_session_vnc_save':
			throw new Error(t('web.https_app_only'));
		case 'bmc_reset_bmc': {
			const c = bmc.get(args.connectionId);
			if (!c) throw CLOSED();
			await c.conn.call(command, args);
			// Its login is gone with it.
			bmc.delete(args.connectionId);
			release(c.conn);
			return undefined;
		}
	}
	if (command.startsWith('proxmox_')) {
		const c = proxmox.get(args.connectionId);
		if (!c) throw CLOSED();
		return c.conn.call(command, args);
	}
	if (command.startsWith('bmc_')) {
		const c = bmc.get(args.connectionId);
		if (!c) throw CLOSED();
		return c.conn.call(command, args);
	}
	throw new Error(t('web.https_app_only'));
}
