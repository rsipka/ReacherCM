// HTTPS sessions in the web app: Proxmox, server management (Redfish), S3,
// MQTT and Kubernetes.
// The app's own pages for them run here unchanged (see ../desk/); their
// commands come to `webInvoke`, which runs the app's own Rust code for them
// as WebAssembly (src-tauri/crates/web-ssh: WebProxmox, WebBmc) over
// connections this page opens through the session's route.

import { t } from '../../../src/lib/i18n';
import { savedLogin, wasm, WebBmc, WebK8s, WebMqtt, WebProxmox, type WebK8sLog, type WebTcp } from './ssh';
import { emit } from '../desk/event';
import { getTabs } from '../desk/tabs';
import * as store from './store';
import { defaultPort, type Found } from './route';

export type HttpsKind = 'proxmox' | 'bmc' | 's3' | 'mqtt' | 'k8s';

/** An open session tab: its saved session and how to reach its server. */
export interface HttpsSession {
	kind: HttpsKind;
	found: Found;
	/** A new connection to the server, through the session's route; to
	 *  another host than the session's when named (an S3 bucket's own). */
	opener: (host?: string) => Promise<WebTcp>;
}

// Everything here is keyed by the page's tab (`tabKey`), never by the saved
// session alone: two tabs of one session keep their own logins, closing one
// leaves the other's alone, and a console goes through the tab it came from.
const sessions = new Map<string, HttpsSession>();
const proxmox = new Map<string, { tabKey: string; conn: WebProxmox }>();
const bmc = new Map<string, { tabKey: string; conn: WebBmc }>();
const mqtt = new Map<string, { tabKey: string; conn: WebMqtt }>();
/** Open clusters by their tab's key, and their followed logs. */
const k8s = new Map<string, { tabKey: string; conn: WebK8s }>();
const k8sLogs = new Map<string, { key: string; log: WebK8sLog }>();

/** A saved Kubernetes cluster (the app's, from the vault), as its tab and
 *  the Kubernetes page know it. */
export interface K8sCluster {
	id: string;
	name: string;
	kubeconfig: string;
	context: string;
	route: { kind: string; sessionId?: string };
	through?: Record<string, any>[] | null;
	environment: string;
	readOnly: boolean;
	namespace: string | null;
	lastUsedAt: number;
	tags: string[];
	/** From its kubeconfig. */
	server: string;
	user: string;
}

let clusterList: K8sCluster[] = [];

/** The saved clusters, for the Kubernetes page's list. */
export function setClusters(list: K8sCluster[]): void {
	clusterList = list;
}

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
	for (const [id, c] of mqtt) if (c.tabKey === key) dropMqtt(id);
	for (const [id, c] of k8s) if (c.tabKey === key) dropK8s(id);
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

function dropMqtt(id: string): void {
	const c = mqtt.get(id);
	if (!c) return;
	mqtt.delete(id);
	// A DISCONNECT goes out, then the connection closes.
	c.conn.close();
	c.conn.free();
}

function dropK8s(key: string): void {
	const c = k8s.get(key);
	if (!c) return;
	k8s.delete(key);
	for (const [id, l] of k8sLogs) if (l.key === key) stopLog(id);
	c.conn.close();
	c.conn.free();
}

function stopLog(streamId: string): void {
	const l = k8sLogs.get(streamId);
	if (!l) return;
	k8sLogs.delete(streamId);
	l.log.stop();
	l.log.free();
}

/* ---- Certificates ---- */

/** Certificates this browser trusts, by `kind:host:port`; the session's own
 *  (trusted in the app, synced with it) count too. */
const CERTS = 'https-certs';

/** A session's port, or its kind's usual one. */
export function httpsPort(kind: HttpsKind, raw: Record<string, any>): number {
	return defaultPort({ ...raw, kind });
}

function port(kind: HttpsKind, raw: Record<string, any>): number {
	return httpsPort(kind, raw);
}

function certKey(kind: HttpsKind, raw: Record<string, any>): string {
	return `${kind}:${String(raw.host ?? '').trim().toLowerCase()}:${port(kind, raw)}`;
}

export async function trusted(kind: HttpsKind, raw: Record<string, any>): Promise<string[]> {
	const own: unknown = raw[kind]?.certs;
	const saved = Array.isArray(own) ? own.filter((c): c is string => typeof c === 'string') : [];
	const known = (await store.get<Record<string, string[]>>(CERTS)) ?? {};
	return [...new Set([...saved, ...(known[certKey(kind, raw)] ?? [])])];
}

export async function trust(kind: HttpsKind, sessionId: string, fingerprint: string): Promise<void> {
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

/** An S3 session as `WebS3.connect` takes it: the access key is the
 *  session's user name, the secret key its password. */
export async function describedS3(s: HttpsSession): Promise<string> {
	const raw = s.found.raw;
	const login = savedLogin(raw, s.found.credentials, s.found.folders);
	const o = raw.s3 && typeof raw.s3 === 'object' ? raw.s3 : {};
	return JSON.stringify({
		host: String(raw.host ?? '').trim(),
		port: Number(raw.port) || 0,
		http: !!o.http,
		region: o.region ?? null,
		pathStyle: typeof o.path_style === 'boolean' ? o.path_style : null,
		bucket: o.bucket ?? null,
		accessKey: login.username || raw.username || '',
		secretKey: login.password ?? '',
		trusted: await trusted('s3', raw)
	});
}

/** An MQTT session as `WebMqtt.connect` takes it. */
async function describedMqtt(s: HttpsSession): Promise<string> {
	const raw = s.found.raw;
	const login = savedLogin(raw, s.found.credentials, s.found.folders);
	const o = raw.mqtt && typeof raw.mqtt === 'object' ? raw.mqtt : {};
	return JSON.stringify({
		host: String(raw.host ?? '').trim(),
		port: httpsPort('mqtt', raw),
		transport: o.transport ?? null,
		wsPath: o.ws_path ?? null,
		clientId: o.client_id ?? null,
		keepAlive: Number(o.keep_alive) || null,
		username: login.username || raw.username || '',
		password: login.password ?? '',
		subscriptions: Array.isArray(o.subscriptions) ? o.subscriptions : [],
		clientCert: o.client_cert ?? null,
		clientKey: o.client_key ?? null,
		trusted: await trusted('mqtt', raw)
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

		case 'mqtt_connect': {
			const s = need(args.sessionId);
			await wasm();
			const id: string = args.id;
			const key: string = args.sessionId;
			const opened = (await track(key, WebMqtt.connect(await describedMqtt(s), s.opener, (e: unknown) => emit(`mqtt-event-${id}`, e), args.password ?? undefined))) as {
				mqtt: WebMqtt;
				clientId: string;
				filters: string[];
			};
			// The tab closed meanwhile: nothing would end this connection.
			if (gone(key)) {
				opened.mqtt.close();
				opened.mqtt.free();
				throw CLOSED();
			}
			dropMqtt(id);
			mqtt.set(id, { tabKey: args.sessionId, conn: opened.mqtt });
			return { clientId: opened.clientId, filters: opened.filters };
		}
		case 'mqtt_disconnect':
			dropMqtt(args.connectionId);
			return undefined;
		case 'mqtt_session_cert_trust':
			return trust('mqtt', args.sessionId, args.fingerprint);
		case 'mqtt_publish':
		case 'mqtt_subscribe':
		case 'mqtt_unsubscribe': {
			const c = mqtt.get(args.connectionId);
			if (!c) throw CLOSED();
			if (command === 'mqtt_publish') return c.conn.publish(args.topic, args.payload, args.qos, args.retain);
			if (command === 'mqtt_subscribe') return c.conn.subscribe(args.filters, args.qos ?? 1);
			return c.conn.unsubscribe(args.filters);
		}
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
	if (command.startsWith('k8s_')) return runK8s(command, args);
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

/** The ClusterView the app's `k8s_clusters` gives for a saved cluster. */
function clusterView(c: K8sCluster) {
	return {
		id: c.id,
		name: c.name,
		context: c.context,
		server: c.server,
		user: c.user,
		route: c.route,
		through: c.through ?? null,
		environment: c.environment,
		readOnly: c.readOnly,
		namespace: c.namespace,
		lastUsedAt: c.lastUsedAt,
		tags: c.tags
	};
}

/** The key of a tab open on cluster `id` (its route): the showing one
 *  first. A page switching clusters uses that cluster's tab. */
function clusterTab(id: string): string | undefined {
	const keys = [...sessions.keys()].filter((k) => savedSessionId(k) === id);
	// A page's tab id is its login key (HttpsPanel).
	const showing = getTabs().find((tab) => tab.active && keys.includes(tab.id));
	return showing ? showing.id : keys[0];
}

function openCluster(key: unknown): WebK8s {
	const c = typeof key === 'string' ? k8s.get(key) : undefined;
	if (!c) throw new Error('Not connected to that cluster; open it again.');
	return c.conn;
}

async function runK8s(command: string, args: Record<string, any>): Promise<unknown> {
	switch (command) {
		case 'k8s_clusters':
			// Only clusters open in a tab: each connects through its tab's route.
			return clusterList.filter((c) => clusterTab(c.id)).map(clusterView);
		case 'k8s_contexts':
			await wasm();
			return WebK8s.contexts(String(args.yaml ?? ''));
		case 'k8s_open': {
			const id: string = args.clusterId;
			const cluster = clusterList.find((c) => c.id === id);
			// Each cluster opens in a tab of its own, through its route.
			const tab = clusterTab(id);
			const s = tab ? sessions.get(tab) : undefined;
			if (!cluster || !tab || !s) throw new Error(t('web.k8s_open_from_list'));
			await wasm();
			const conn = (await track(tab, WebK8s.open(cluster.kubeconfig, cluster.context, s.opener, cluster.readOnly))) as WebK8s;
			// The tab closed meanwhile: nothing would end this connection.
			if (gone(tab)) {
				conn.close();
				conn.free();
				throw CLOSED();
			}
			// Its own key: two pages may open the same cluster.
			const key = `${tab}#${crypto.randomUUID()}`;
			k8s.set(key, { tabKey: tab, conn });
			const opened = conn.opened() as { version: string; namespace: string };
			return { key, version: opened.version, namespace: cluster.namespace || opened.namespace, readOnly: cluster.readOnly };
		}
		case 'k8s_close':
			dropK8s(args.key);
			return undefined;
		case 'k8s_logs': {
			const conn = openCluster(args.key);
			stopLog(args.streamId);
			const channel = args.onData as { onmessage: (text: string) => void };
			const log = conn.logs(args.namespace, args.pod, args.container ?? undefined, JSON.stringify(args.view ?? {}), (text: string) => channel.onmessage(text));
			k8sLogs.set(args.streamId, { key: args.key, log });
			return undefined;
		}
		case 'k8s_logs_stop':
			stopLog(args.streamId);
			return undefined;
		case 'k8s_namespaces':
		case 'k8s_pods':
		case 'k8s_workloads':
		case 'k8s_objects':
		case 'k8s_events':
		case 'k8s_get_yaml':
		case 'k8s_replace_yaml':
		case 'k8s_delete':
		case 'k8s_scale':
		case 'k8s_restart':
		case 'k8s_helm_releases':
		case 'k8s_helm_history':
		case 'k8s_helm_detail':
			return openCluster(args.key).call(command, JSON.stringify(args));
	}
	// Saving or deleting a cluster, Helm changes and log files inside pods.
	throw new Error(t('web.https_app_only'));
}
