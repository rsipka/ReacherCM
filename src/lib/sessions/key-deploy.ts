/**
 * Putting a vault key on many servers at once.
 *
 * Each server is reached the way its saved session logs in (saved password,
 * password manager entry, key or agent, its jump hosts and proxy), without a
 * tab and without asking for anything: a session that would need a typed
 * password, or a personal login not yet chosen, is skipped with a reason.
 * The key is added by the backend (src-tauri/src/ssh/key_deploy.rs), then a
 * fresh login with the new key alone is tried. POSIX failures need manual
 * cleanup because external writers may change the file during verification.
 */

import type { SessionConfig, JumpHostConfig } from '#lib/ipc/sessions.js';
import { sessionKind } from '#lib/ipc/sessions.js';
import { sshConnect, sshDisconnect, type JumpHostConnectParams, type SshConnectParams } from '#lib/ipc/ssh.js';
import { sshKeyDeploy, type DeployAction, type DeployOutcome, type DeployPlatform, type DeployTarget } from '#lib/ipc/sshkeys.js';

/** What the far side runs, from the OS the session was seen with. */
export function platformFor(detectedOs: string | null | undefined): DeployPlatform {
	if (detectedOs === 'windows') return 'windows';
	if (detectedOs === 'mikrotik' || detectedOs === 'routeros') return 'mikrotik';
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
		agentKey: a.agent_key,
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
			agentKey: a.agent_key,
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
							agentKey: self.agentKey,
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

export type StepState = 'waiting' | 'connecting' | 'adding' | 'testing' | 'removing' | 'undoing' | 'done';

export interface HostResult {
	state: StepState;
	/** added: added and a login with it worked; present: it was there already;
	 *  unverified: added, no login test for that kind of target; removed;
	 *  absent: it was not there; rotated: new key in and proven, old one out;
	 *  failed; skipped: could not be reached unattended, or not safe. */
	result?: 'added' | 'present' | 'unverified' | 'removed' | 'absent' | 'rotated' | 'failed' | 'skipped';
	/** A translation key with what went wrong, and the server's own words. */
	reason?: string;
	detail?: string;
	file?: string | null;
	/** Rotate: this server's session still logs in with the old key. */
	usesOldKey?: boolean;
}

/** What to do on every server. */
export type Operation =
	| { kind: 'deploy'; keyId: string; passphrase?: string }
	| { kind: 'immurok'; publicKey: string }
	/** A vault key, or a public line seen on a server; `comment` keeps the
	 *  line as a comment instead of deleting it. */
	| { kind: 'remove'; keyId?: string; publicKey?: string; comment: boolean }
	/** The new key goes in and must log in before the old one comes out. */
	| { kind: 'rotate'; oldKeyId: string; newKeyId: string; passphrase?: string };

export interface DeployRun {
	op: Operation;
	target: DeployTarget;
	/** Delete this run's backups on a server once its change is proven. */
	dropBackups?: boolean;
	/** Jump hosts always take the key for the user they log in as. */
	isJump: (h: DeployHost) => boolean;
	onstep: (h: DeployHost, r: HostResult) => void;
}

function failReason(o: DeployOutcome): string {
	const known = ['no_sudo', 'sudo_password', 'no_user', 'mkdir', 'backup', 'write', 'undo', 'not_posix', 'routeros', 'no_answer'];
	return o.code && known.includes(o.code) ? `sshkeys.deploy_fail_${o.code}` : 'sshkeys.deploy_fail_write';
}

/** A fresh login; null when it worked, else what was said. */
async function tryLogin(params: Omit<SshConnectParams, 'id'>): Promise<string | null> {
	const id = crypto.randomUUID();
	try {
		await sshConnect({ ...params, id });
		return null;
	} catch (e) {
		return String(e);
	} finally {
		void sshDisconnect(id).catch(() => {});
	}
}

type VerificationKey = { keyId: string; publicKey?: never } | { publicKey: string; keyId?: never };

/** Preserve the route and replace only the login being tested. */
function withKey(p: Omit<SshConnectParams, 'id'>, target: DeployTarget, key: VerificationKey, passphrase?: string): Omit<SshConnectParams, 'id'> {
	return {
		...p,
		username: target.kind === 'user' ? target.name : p.username,
		authMethod: key.publicKey !== undefined ? 'agent' : 'key',
		deploymentKeyTest: true,
		deploymentImmurokKey: key.publicKey,
		agentKey: undefined,
		sshOptions: p.sshOptions ? { ...p.sshOptions, agent_key: null } : p.sshOptions,
		keyId: key.keyId,
		keyPath: undefined,
		keyPassphrase: passphrase || undefined,
		keyPassphraseRef: undefined,
		password: undefined,
		passwordRef: undefined,
		tryAgentKeys: false
	};
}

/** Whether the change is to the file our own login reads, so it can lock us out. */
function ownLogin(target: DeployTarget): boolean {
	return target.kind === 'login' || target.kind === 'windowsAdmin';
}

/** One server: log in with its saved login, make the change, prove a login
 *  still works, and take the change back if it does not. */
export async function deployTo(h: DeployHost, run: DeployRun): Promise<HostResult> {
	const step = (r: HostResult): HostResult => {
		run.onstep(h, r);
		return r;
	};
	// RouterOS removal relies on key-owner. Immurok public lines have no
	// owner comment, so a failed verification could leave the key installed.
	if (run.op.kind === 'immurok' && h.platform === 'mikrotik') {
		return step({ state: 'done', result: 'skipped', reason: 'sshkeys.deploy_blocked_immurok_routeros' });
	}
	if (!h.params) return step({ state: 'done', result: 'skipped', reason: `sshkeys.deploy_blocked_${h.blocked ?? 'no_saved_login'}` });
	const params = h.params;
	// A jump login must not turn a custom-file operation into a full rotation.
	if (run.op.kind === 'rotate' && run.target.kind === 'path' && run.isJump(h)) {
		return step({ state: 'done', result: 'skipped' });
	}
	const target: DeployTarget = run.isJump(h) ? { kind: 'login' } : run.target;
	const op = run.op;
	const loginKey = params.authMethod === 'key' ? params.keyId : undefined;
	// Removing the very key this server is logged in with leaves no way in
	// to prove anything: that is what Rotate is for.
	if (op.kind === 'remove' && op.keyId && loginKey === op.keyId && ownLogin(target)) {
		return step({ state: 'done', result: 'skipped', reason: 'sshkeys.deploy_blocked_uses_this_key' });
	}
	const id = crypto.randomUUID();
	step({ state: 'connecting' });
	try {
		await sshConnect({ ...params, id });
	} catch (e) {
		return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_connect', detail: String(e) });
	}
	const act = (action: DeployAction, key: { keyId?: string; publicKey?: string }, backup?: string | null) =>
		sshKeyDeploy({ connectionId: id, ...key, platform: h.platform, target, loginUser: params.username, action, backup });
	const backups: { key: { keyId?: string; publicKey?: string }; path: string }[] = [];
	const finish = async (r: HostResult): Promise<HostResult> => {
		if (run.dropBackups && (r.result === 'added' || r.result === 'removed' || r.result === 'rotated')) {
			for (const b of backups) await act('dropbackup', b.key, b.path).catch(() => null);
		}
		return step(r);
	};
	/** Put a change back; the result says whether that worked. */
	// 'undo' takes an added key back out; 'restore' puts a removed one back.
	const undo = async (how: 'undo' | 'restore', key: { keyId?: string; publicKey?: string }, out: DeployOutcome, refused: string, done: string, kept: string): Promise<HostResult> => {
		// POSIX has no lock shared with every editor of authorized_keys.
		// Keep the backup and report the live change even if SSH is gone.
		if (h.platform === 'posix') {
			return step({
				state: 'done', result: 'failed', file: out.file,
				reason: how === 'undo' ? 'sshkeys.manual_cleanup' : 'sshkeys.manual_restore',
				detail: [out.backup, refused].filter(Boolean).join('\n')
			});
		}
		step({ state: 'undoing', file: out.file });
		const back = await act(how, key, out.backup).catch((e) => ({ status: 'failed', detail: String(e) }) as DeployOutcome);
		if (back.code === 'conflict') {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_conflict', detail: refused, file: out.file });
		}
		const ok = back.status === 'undone';
		return step({ state: 'done', result: 'failed', reason: ok ? done : kept, detail: ok ? refused : `${refused}\n${back.detail}`.trim(), file: out.file });
	};
	try {
		if (op.kind === 'remove') {
			const key = op.keyId ? { keyId: op.keyId } : { publicKey: op.publicKey };
			step({ state: 'removing' });
			let out: DeployOutcome;
			try {
				out = await act(op.comment ? 'comment' : 'remove', key);
			} catch (e) {
				return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_write', detail: String(e) });
			}
			if (out.status === 'absent') return step({ state: 'done', result: 'absent', file: out.file });
			if (out.status !== 'removed') return step({ state: 'done', result: 'failed', reason: failReason(out), detail: out.detail, file: out.file });
			if (out.backup) backups.push({ key, path: out.backup });
			if (ownLogin(target)) {
				step({ state: 'testing', file: out.file });
				const refused = await tryLogin(params);
				if (refused !== null) return undo('restore', key, out, refused, 'sshkeys.deploy_fail_lockout_undone', 'sshkeys.deploy_fail_login_kept');
			}
			return finish({ state: 'done', result: 'removed', file: out.file });
		}

		const newKey: VerificationKey = op.kind === 'immurok'
			? { publicKey: op.publicKey }
			: { keyId: op.kind === 'deploy' ? op.keyId : op.newKeyId };
		const passphrase = op.kind === 'immurok' ? undefined : op.passphrase;
		step({ state: 'adding' });
		let added: DeployOutcome;
		try {
			added = await act('add', newKey);
		} catch (e) {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_write', detail: String(e) });
		}
		if (added.status !== 'added' && added.status !== 'present') {
			return step({ state: 'done', result: 'failed', reason: failReason(added), detail: added.detail, file: added.file });
		}
		if (added.backup) backups.push({ key: newKey, path: added.backup });
		// A custom file may not be read by sshd. Preserve the old key and
		// the backup even when the replacement was already in the file.
		if (target.kind === 'path') {
			return step({ state: 'done', result: added.status === 'present' ? 'present' : 'unverified', file: added.file });
		}
		if (op.kind === 'deploy' && added.status === 'present') return step({ state: 'done', result: 'present', file: added.file });
		step({ state: 'testing', file: added.file });
		const refused = await tryLogin(withKey(params, target, newKey, passphrase));
		if (refused !== null) {
			if (added.status === 'present') return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_new_refused', detail: refused, file: added.file });
			return undo('undo', newKey, added, refused, 'sshkeys.deploy_fail_login_undone', 'sshkeys.deploy_fail_login_kept');
		}
		if (op.kind !== 'rotate') return finish({ state: 'done', result: added.status, file: added.file });

		// Rotate: the new key is proven, so the old one can go.
		step({ state: 'removing', file: added.file });
		const old = { keyId: op.oldKeyId };
		let removed: DeployOutcome;
		try {
			removed = await act('remove', old);
		} catch (e) {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_old_kept', detail: String(e), file: added.file });
		}
		if (removed.status === 'failed') {
			return step({ state: 'done', result: 'failed', reason: 'sshkeys.deploy_fail_old_kept', detail: removed.detail, file: added.file });
		}
		if (removed.backup) backups.push({ key: old, path: removed.backup });
		if (removed.status === 'removed') {
			step({ state: 'testing', file: removed.file });
			const refused = await tryLogin(withKey(params, target, newKey, passphrase));
			if (refused !== null) return undo('restore', old, removed, refused, 'sshkeys.deploy_fail_lockout_undone', 'sshkeys.deploy_fail_login_kept');
		}
		return finish({ state: 'done', result: 'rotated', file: added.file, usesOldKey: loginKey === op.oldKeyId });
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
