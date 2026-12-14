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

const sessions = new Map<string, HttpsSession>();
const proxmox = new Map<string, { sessionId: string; conn: WebProxmox }>();
const bmc = new Map<string, { sessionId: string; conn: WebBmc }>();

export function registerHttps(sessionId: string, session: HttpsSession): void {
	sessions.set(sessionId, session);
}

/** The tab closed: its logins go too. */
export function unregisterHttps(sessionId: string, session: HttpsSession): void {
	if (sessions.get(sessionId) !== session) return;
	sessions.delete(sessionId);
	for (const [id, c] of proxmox) if (c.sessionId === sessionId) dropProxmox(id);
	for (const [id, c] of bmc) if (c.sessionId === sessionId) void dropBmc(id);
}

/** The open Proxmox login of a session, for its consoles. */
export function proxmoxFor(sessionId: string): WebProxmox | null {
	for (const c of proxmox.values()) if (c.sessionId === sessionId) return c.conn;
	return null;
}

/** The session's own tab is open (its consoles and text console go through it). */
export function httpsSession(sessionId: string): HttpsSession | null {
	return sessions.get(sessionId) ?? null;
}

function dropProxmox(id: string): void {
	const c = proxmox.get(id);
	if (!c) return;
	proxmox.delete(id);
	c.conn.close();
	c.conn.free();
}

async function dropBmc(id: string): Promise<void> {
	const c = bmc.get(id);
	if (!c) return;
	bmc.delete(id);
	// A BMC has only a few login slots: give this one back.
	await c.conn.close().catch(() => undefined);
	c.conn.free();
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
			const conn = (await WebProxmox.connect(await described('proxmox', s), s.opener, args.password ?? undefined, args.otp ?? undefined)) as WebProxmox;
			dropProxmox(args.id);
			proxmox.set(args.id, { sessionId: args.sessionId, conn });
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
			const conn = (await WebBmc.connect(await described('bmc', s), s.opener, args.password ?? undefined)) as WebBmc;
			await dropBmc(args.id);
			bmc.set(args.id, { sessionId: args.sessionId, conn });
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
			c.conn.free();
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
