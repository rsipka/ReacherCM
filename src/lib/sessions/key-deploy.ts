/**
 * Putting a vault key on many servers at once.
 *
 * Each server is reached the way its saved session logs in (saved password,
 * password manager entry, key or agent, its jump hosts and proxy), without a
 * tab and without asking for anything: a session that would need a typed
 * password, or a personal login not yet chosen, is skipped with a reason.
 * The key is added by the backend (src-tauri/src/ssh/key_deploy.rs), then a
 * fresh login with the new key alone is tried; if that fails the change is
 * taken back.
 */

import type { SessionConfig, JumpHostConfig } from '#lib/ipc/sessions.js';
import { sessionKind } from '#lib/ipc/sessions.js';
import { sshConnect, sshDisconnect, type JumpHostConnectParams, type SshConnectParams } from '#lib/ipc/ssh.js';
import { sshKeyDeploy, type DeployOutcome, type DeployPlatform, type DeployTarget } from '#lib/ipc/sshkeys.js';

/** What the far side runs, from the OS the session was seen with. */
export function platformFor(detectedOs: string | null | undefined): DeployPlatform {
	if (detectedOs === 'windows') return 'windows';
	if (detectedOs === 'mikrotik') return 'mikrotik';
	return 'posix';
}

/** A server the key can go to: a saved session, or a jump host on the way to one. */
export interface DeployHost {
	/** Stable id: the session id, or `jump:user@host:port`. */
	id: string;
	name: string;
	platform: DeployPlatform;
	/** The login as the session makes it; null with the reason it cannot be made unattended. */
	params: Omit<SshConnectParams, 'id'> | null;
	blocked?: 'no_saved_login' | 'personal_login' | 'manager_entry' | 'not_ssh';
	/** For a jump host: the sessions it is on the way to. */
	jumpFor?: string[];
}

function hop(j: JumpHostConfig): JumpHostConnectParams {
	const a = j.auth_method;
	return {
		host: j.host,
		port: j.port,
		username: j.username,
		authMethod: a.type === 'Key' ? 'key' : a.type.toLowerCase(),
		password: a.type === 'Password' && !a.password_ref ? a.password : undefined,
		passwordRef: a.type === 'Password' ? (a.password_ref ?? undefined) : undefined,
		keyPath: a.type === 'Key' ? a.path : undefined,
		keyId: a.type === 'Key' ? a.key_id : undefined,
		keyPassphrase: a.type === 'Key' && !a.passphrase_ref ? a.passphrase : undefined,
		keyPassphraseRef: a.type === 'Key' ? (a.passphrase_ref ?? undefined) : undefined
	};
}

/** A login that needs nothing typed. */
function unattended(a: SessionConfig['auth_method']): boolean {
	if (a.type === 'Agent') return true;
	if (a.type === 'Password') return !!a.password || !!a.password_ref;
	return !!a.key_id || !!a.path?.trim();
}

const quiet = {
	cols: 80,
	rows: 24,
	injectColors: false,
	showLoginMessage: false,
	sessionLog: null,
	tmux: null,
	x11Desktop: null
} as const;

/** How a saved session logs in, for a run with nobody to ask. Its main
 *  address, with its jump hosts, proxy and WireGuard tunnel. */
export function sessionHost(s: SessionConfig): DeployHost {
	const base = { id: s.id, name: s.name, platform: platformFor(s.detected_os) };
	if (sessionKind(s) !== 'ssh') return { ...base, params: null, blocked: 'not_ssh' };
	if (s.credential?.personal_target && s.credential.missing) return { ...base, params: null, blocked: 'personal_login' };
	if ((s.jump_chain ?? []).some((j) => j.credential?.personal_target && j.credential.missing)) {
		return { ...base, params: null, blocked: 'personal_login' };
	}
	if (!unattended(s.auth_method) || (s.jump_chain ?? []).some((j) => !unattended(j.auth_method))) {
		return { ...base, params: null, blocked: 'no_saved_login' };
	}
	const a = s.auth_method;
	return {
		...base,
		params: {
			...quiet,
			host: s.host,
			port: s.port,
			username: s.username,
			authMethod: a.type === 'Key' ? 'key' : a.type.toLowerCase(),
			password: a.type === 'Password' && !a.password_ref ? a.password : undefined,
			passwordRef: a.type === 'Password' ? (a.password_ref ?? undefined) : undefined,
			keyPath: a.type === 'Key' ? a.path?.trim() || undefined : undefined,
			keyId: a.type === 'Key' ? a.key_id : undefined,
			keyPassphrase: a.type === 'Key' && !a.passphrase_ref ? a.passphrase : undefined,
			keyPassphraseRef: a.type === 'Key' ? (a.passphrase_ref ?? undefined) : undefined,
			tryAgentKeys: a.type === 'Key' && s.try_agent_keys === true,
			sshOptions: s.ssh_options ?? null,
			terminal: s.terminal ?? null,
			sessionId: s.id,
			jumpChain: s.jump_chain?.length ? s.jump_chain.map(hop) : undefined,
			wireguard: s.wireguard_id?.trim() || null,
			proxy: s.proxy?.host
				? {
						proxy_type: s.proxy.proxy_type,
						host: s.proxy.host,
						port: s.proxy.port,
						username: s.proxy.username ?? undefined,
						password: s.proxy.password_ref ? undefined : (s.proxy.password ?? undefined),
						password_ref: s.proxy.password_ref ?? undefined
					}
				: undefined
		}
	};
}

function hopKey(j: { username: string; host: string; port: number }): string {
	return `jump:${j.username}@${j.host}:${j.port}`;
}

/** The jump hosts on the way to these sessions, each once, in the order
 *  first met. Each is reached through the hops before it. A jump host that
 *  is also a saved session takes that session's OS. */
export function jumpHosts(chosen: SessionConfig[], all: SessionConfig[]): DeployHost[] {
	const out = new Map<string, DeployHost>();
	for (const s of chosen) {
		if (sessionKind(s) !== 'ssh') continue;
		const chain = s.jump_chain ?? [];
		chain.forEach((j, i) => {
			const id = hopKey(j);
			const known = out.get(id);
			if (known) {
				if (!known.jumpFor?.includes(s.name)) known.jumpFor?.push(s.name);
				return;
			}
			const name = j.port === 22 ? `${j.username}@${j.host}` : `${j.username}@${j.host}:${j.port}`;
			const twin = all.find((x) => x.host === j.host && x.port === j.port && sessionKind(x) === 'ssh');
			const platform = platformFor(twin?.detected_os);
			const blocked =
				j.credential?.personal_target && j.credential.missing
					? ('personal_login' as const)
					: chain.slice(0, i + 1).some((h) => !unattended(h.auth_method))
						? ('no_saved_login' as const)
						: chain.slice(0, i + 1).some((h) => !!h.auth_method.password_ref || !!h.auth_method.passphrase_ref)
							? ('manager_entry' as const)
							: undefined;
			const self = hop(j);
			out.set(id, {
				id,
				name,
				platform,
				jumpFor: [s.name],
				blocked,
				params: blocked
					? null
					: {
							...quiet,
							host: j.host,
							port: j.port,
							username: j.username,
							authMethod: self.authMethod,
							password: self.password,
							passwordRef: self.passwordRef,
							keyPath: self.keyPath,
							keyId: self.keyId,
							keyPassphrase: self.keyPassphrase,
							keyPassphraseRef: self.keyPassphraseRef,
							// Password manager entries are only for the session's own
							// login, so a jump host with one is skipped above.
							sessionId: null,
							jumpChain: i > 0 ? chain.slice(0, i).map(hop) : undefined,
							wireguard: i === 0 ? s.wireguard_id?.trim() || null : null
						}
				});
		});
	}
	return [...out.values()];
}

export type StepState = 'waiting' | 'connecting' | 'adding' | 'testing' | 'undoing' | 'done';

export interface HostResult {
	state: StepState;
	/** added: added and a login with it worked; present: it was there already;
	 *  unverified: added, no login test for that kind of target; failed;
	 *  skipped: could not be reached unattended. */
	result?: 'added' | 'present' | 'unverified' | 'failed' | 'skipped';
	/** A translation key with what went wrong, and the server's own words. */
	reason?: string;
	detail?: string;
	file?: string | null;
}

export interface DeployRun {
	keyId: string;
	target: DeployTarget;
	/** The passphrase to test the login with, when the vault does not keep it. */
	passphrase?: string;
	/** Jump hosts always take the key for the user they log in as. */
	isJump: (h: DeployHost) => boolean;
	onstep: (h: DeployHost, r: HostResult) => void;
}

function failReason(o: DeployOutcome): string {
	const known = ['no_sudo', 'sudo_password', 'no_user', 'mkdir', 'backup', 'write', 'undo', 'not_posix', 'routeros', 'no_answer'];
	return o.code && known.includes(o.code) ? `sshkeys.deploy_fail_${o.code}` : 'sshkeys.deploy_fail_write';
}

/** One server: log in, add, test a login with the key, take it back if that fails. */
export async function deployTo(h: DeployHost, run: DeployRun): Promise<HostResult> {
	const step = (r: HostResult): HostResult => {
		run.onstep(h, r);
		return r;
	};
	if (!h.params) return step({ state: 'done', result: 'skipped', reason: `sshkeys.deploy_blocked_${h.blocked ?? 'no_saved_login'}` });
	const target: DeployTarget = run.isJump(h) ? { kind: 'login' } : run.target;
	const id = crypto.randomUUID();
	step({ state: 'connecting' });
	try {
		await sshConnect({ ...h.params, id });
	} catch (e) {
		return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_connect', detail: String(e) });
	}
	try {
		step({ state: 'adding' });
		let out: DeployOutcome;
		try {
			out = await sshKeyDeploy({ connectionId: id, keyId: run.keyId, platform: h.platform, target, loginUser: h.params.username });
		} catch (e) {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_write', detail: String(e) });
		}
		if (out.status === 'present') return step({ state: 'done', result: 'present', file: out.file });
		if (out.status !== 'added') return step({ state: 'done', result: 'failed', reason: failReason(out), detail: out.detail, file: out.file });
		// A file named by hand may not be one sshd reads: nothing to log in to.
		if (target.kind === 'path') return step({ state: 'done', result: 'unverified', file: out.file });

		step({ state: 'testing', file: out.file });
		const testId = crypto.randomUUID();
		let refused: string | null = null;
		try {
			await sshConnect({
				...h.params,
				id: testId,
				username: target.kind === 'user' ? target.name : h.params.username,
				authMethod: 'key',
				keyId: run.keyId,
				keyPath: undefined,
				keyPassphrase: run.passphrase || undefined,
				keyPassphraseRef: undefined,
				password: undefined,
				passwordRef: undefined,
				tryAgentKeys: false
			});
		} catch (e) {
			refused = String(e);
		} finally {
			void sshDisconnect(testId).catch(() => {});
		}
		if (refused === null) return step({ state: 'done', result: 'added', file: out.file });

		step({ state: 'undoing', file: out.file });
		try {
			const back = await sshKeyDeploy({
				connectionId: id,
				keyId: run.keyId,
				platform: h.platform,
				target,
				loginUser: h.params.username,
				undo: true,
				backup: out.backup
			});
			const undone = back.status === 'undone';
			return step({
				state: 'done',
				result: 'failed',
				reason: undone ? 'sshkeys.deploy_fail_login_undone' : 'sshkeys.deploy_fail_login_kept',
				detail: undone ? refused : `${refused}\n${back.detail}`.trim(),
				file: out.file
			});
		} catch (e) {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_login_kept', detail: `${refused}\n${String(e)}`, file: out.file });
		}
	} finally {
		void sshDisconnect(id).catch(() => {});
	}
}

/** Every server, a few at a time. */
export async function deployAll(hosts: DeployHost[], run: DeployRun, parallel = 4): Promise<Map<string, HostResult>> {
	const results = new Map<string, HostResult>();
	let next = 0;
	async function worker(): Promise<void> {
		while (next < hosts.length) {
			const h = hosts[next++];
			results.set(h.id, await deployTo(h, run));
		}
	}
	await Promise.all(Array.from({ length: Math.min(parallel, hosts.length) }, worker));
	return results;
}
