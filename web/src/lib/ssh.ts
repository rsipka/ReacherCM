// SSH in the browser through a Reacher Link agent. The pass comes from the
// Sync API; the connection itself (hub WebSocket, TLS pinned to the agent,
// SSH) runs in WebAssembly: src-tauri/crates/web-ssh.

import init, { WebSsh } from '../wasm/reachercm_web_ssh.js';
import { api, server } from './auth';
import * as store from './store';

let ready: Promise<unknown> | null = null;
async function wasm() {
	ready ??= init();
	await ready;
}

export type { WebSsh };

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

/** The Link agent a session's Connect through names, if it can be used here. */
export function routeAgent(session: Record<string, any>): { agent: string; name: string } | null {
	const route: any[] = Array.isArray(session.route) ? session.route : [];
	if (route.length === 0) return null;
	const first = route[0];
	if (first?.type !== 'link') throw new SshError('web.ssh_route_unsupported');
	if (route.length > 1) throw new SshError('web.ssh_route_unsupported');
	let origin = '';
	try {
		origin = new URL(first.server).origin;
	} catch {
		/* compared below */
	}
	if (origin !== new URL(server()).origin) throw new SshError('web.ssh_other_server');
	return { agent: first.agent, name: first.name || '' };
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

/** A pass for host:port through the agent, then the connection and SSH handshake. */
export async function connect(agent: string, host: string, port: number): Promise<WebSsh> {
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
	const grant = await response.json();
	await wasm();
	try {
		return await WebSsh.connect(grant.hub_url, grant.pass, grant.agent_public_key);
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		const code = message.startsWith('agent:') ? message.slice(6) : '';
		throw new SshError(AGENT_ERRORS[code] ?? 'web.ssh_error_connect', { reason: message });
	}
}

const KNOWN = 'known-hosts';

export type HostCheck = 'known' | 'new' | 'changed';

/**
 * The server key against the session's saved keys (from the app) and the
 * keys this browser trusted before.
 */
export async function checkHostKey(
	session: Record<string, any>,
	target: string,
	key: { algorithm: string; fingerprint: string }
): Promise<HostCheck> {
	const saved: { host: string; fingerprint: string }[] = Array.isArray(session.host_keys) ? session.host_keys : [];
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
}

/** What the session (or its saved credential) logs in with. */
export function savedLogin(session: Record<string, any>, credentials: Map<string, Record<string, any>>): Login {
	const credential = session.credential_id ? credentials.get(session.credential_id) : undefined;
	const auth = credential?.auth_method ?? session.auth_method ?? {};
	const login: Login = { username: session.username || credential?.username || '' };
	if (auth.type === 'Password' && auth.password) login.password = auth.password;
	if (auth.type === 'Key' && auth.key_content) {
		login.key = auth.key_content;
		login.passphrase = auth.passphrase ?? '';
	}
	return login;
}
