import { appliedCredential, DEFAULT_KEY } from './ssh-credential';
export { setPersonalLogins } from './ssh-credential';
// SSH in the browser through a Reacher Link agent. The pass comes from the
// Sync API; the connection itself (hub WebSocket, TLS pinned to the agent,
// SSH) runs in WebAssembly: src-tauri/crates/web-ssh.

import init, { keyState, RdpStart, VncStart, WebCommandCapture, WebBmc, WebK8s, WebK8sLog, WebMqtt, WebProxmox, WebRdp, WebS3, WebSftp, WebSsh, WebTcp, WebTelnet, WebVnc } from '../wasm/reachercm_web_ssh.js';
import { api, server } from './auth';
import * as store from './store';

let ready: Promise<unknown> | null = null;
export async function wasm() {
	ready ??= init();
	await ready;
}

export { keyState, RdpStart, VncStart, WebCommandCapture, WebBmc, WebK8s, WebMqtt, WebProxmox, WebRdp, WebS3, WebSsh, WebTcp, WebTelnet, WebVnc };
export type { WebK8sLog, WebSftp };

export interface Agent {
	id: string;
	name: string;
	organization_name: string;
	online: boolean;
}

/** A failure with a translation key and its parameters. */
export class SshError extends Error {
	constructor(
		readonly key: string,
		readonly params: Record<string, string> = {}
	) {
		super(key);
	}
}

/** Agents this account may use. */
export async function agents(): Promise<Agent[]> {
	const response = await api('/api/v1/link/agents');
	if (response.status === 503 || response.status === 404) throw new SshError('web.ssh_error_unavailable');
	if (!response.ok) throw new SshError('web.ssh_error_connect', { reason: `HTTP ${response.status}` });
	return ((await response.json()).agents ?? []) as Agent[];
}

const PASS_ERRORS: Record<string, string> = {
	two_factor_required: 'web.ssh_error_two_factor',
	agent_access_denied: 'web.ssh_error_access',
	agent_not_found: 'web.ssh_error_access',
	target_not_allowed: 'web.ssh_error_target',
	agent_not_linked: 'web.ssh_error_not_linked'
};

const AGENT_ERRORS: Record<string, string> = {
	target_not_allowed: 'web.ssh_error_target',
	account_not_allowed: 'web.ssh_error_access',
	target_unreachable: 'web.ssh_error_unreachable',
	pass_rejected: 'web.ssh_error_access'
};

interface Grant {
	hub_url: string;
	pass: string;
	agent_public_key: string;
}

/** A pass for host:port through the agent. */
async function grant(agent: string, host: string, port: number): Promise<Grant> {
	const response = await api('/api/v1/link/passes', {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify({ agent_id: agent, host, port })
	});
	if (response.status === 503) throw new SshError('web.ssh_error_unavailable');
	if (!response.ok) {
		const body = await response.json().catch(() => ({}));
		throw new SshError(PASS_ERRORS[body.error] ?? 'web.ssh_error_connect', { reason: body.error ?? `HTTP ${response.status}` });
	}
	const body = await response.json();
	await wasm();
	return body as Grant;
}

/** A failure from the WebAssembly side, as an SshError. */
export function wasmError(error: unknown): SshError {
	if (error instanceof SshError) return error;
	const message = error instanceof Error ? error.message : String(error);
	const code = message.startsWith('agent:') ? message.slice(6) : '';
	return new SshError(AGENT_ERRORS[code] ?? 'web.ssh_error_connect', { reason: message });
}

/** A plain byte connection to host:port through the agent; `stop` ends it (see route.ts `step`). */
export async function connectTcp(agent: string, host: string, port: number, stop?: Promise<string>): Promise<WebTcp> {
	const g = await grant(agent, host, port);
	try {
		return await WebTcp.connect(g.hub_url, g.pass, g.agent_public_key, stop);
	} catch (error) {
		// A stopped step is the caller's to tell (route.ts `step`).
		if (error instanceof Error && error.message.startsWith('stopped:')) throw error;
		throw wasmError(error);
	}
}

const KNOWN = 'known-hosts';

export type HostCheck = 'known' | 'new' | 'changed';

/**
 * The server key against the session's saved keys (from the app) and the
 * keys this browser trusted before.
 */
export async function checkHostKey(
	session: Record<string, any> | null,
	target: string,
	key: { algorithm: string; fingerprint: string }
): Promise<HostCheck> {
	const saved: { host: string; fingerprint: string }[] = Array.isArray(session?.host_keys) ? session.host_keys : [];
	const known = (await store.get<Record<string, string[]>>(KNOWN)) ?? {};
	const fingerprints = [...saved.filter((k) => k.host === target).map((k) => k.fingerprint), ...(known[target] ?? [])];
	if (fingerprints.length === 0) return 'new';
	return fingerprints.includes(key.fingerprint) ? 'known' : 'changed';
}

export async function trustHostKey(target: string, fingerprint: string): Promise<void> {
	const known = (await store.get<Record<string, string[]>>(KNOWN)) ?? {};
	known[target] = [...new Set([...(known[target] ?? []), fingerprint])];
	await store.put(KNOWN, known);
}

/** `host:port`, with brackets around an IPv6 address, as the app saves host keys. */
export function hostPort(host: string, port: number): string {
	return host.includes(':') && !host.startsWith('[') ? `[${host}]:${port}` : `${host}:${port}`;
}

export interface Login {
	username: string;
	password?: string;
	key?: string;
	passphrase?: string;
	/** A saved credential's domain (RDP), when one applies. */
	domain?: string;
}

/**
 * What the session (or its saved credential, linked or from its folder)
 * logs in with. Also takes a jump host of a session or of a route
 * ({ host, port, username, auth_method, credential_id }).
 */
export function savedLogin(
	session: Record<string, any>,
	credentials: Map<string, Record<string, any>>,
	folders?: Map<string, Record<string, any>>
): Login {
	const applied = appliedCredential(session, credentials, folders);
	const credential = applied.credential;
	const auth = applied.auth ?? credential?.auth_method ?? session.auth_method ?? {};
	const login: Login = { username: credential?.username || session.username || '' };
	if (credential?.domain) login.domain = credential.domain;
	if (auth.type === 'Password' && auth.password) login.password = auth.password;
	if (auth.type === 'Key') {
		// A key kept in the session, or one imported into the vault by id
		// ("My default key": the one the person picked as theirs).
		const id = auth.key_id === DEFAULT_KEY ? savedKeys.defaultKey : auth.key_id;
		const stored = id ? savedKeys.keys.get(id) : undefined;
		if (auth.key_content) {
			login.key = auth.key_content;
			login.passphrase = auth.passphrase ?? '';
		} else if (stored?.private_key) {
			login.key = stored.private_key;
			login.passphrase = auth.passphrase || stored.passphrase || '';
		}
	}
	return login;
}

/** The account's imported SSH keys (synced to all devices), by key id. */
const savedKeys: { keys: Map<string, { private_key: string; passphrase?: string }>; defaultKey: string | null } = {
	keys: new Map(),
	defaultKey: null
};

/** Keep the keys the vaults hold while unlocked (empty on lock). */
export function setSavedKeys(keys: Map<string, { private_key: string; passphrase?: string }>, defaultKey: string | null) {
	savedKeys.keys = keys;
	savedKeys.defaultKey = defaultKey;
}
