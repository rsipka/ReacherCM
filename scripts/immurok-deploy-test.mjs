// Exercise the real deployment flow and IPC serialization without touching a device or host.
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

const mocks = {
	'#lib/ipc/sessions.js': 'export const sessionKind = s => s.kind',
	'#lib/ipc/sshkeys.js': 'export const sshKeyDeploy = p => globalThis.deploy(p)',
	'#lib/state/wireguard.svelte.js': 'export function ensureSessionWireguard() {} export function ensureWireguard() {}',
	'@tauri-apps/api/core': 'export const invoke = (cmd, p) => globalThis.ipc(cmd, p)'
};
registerHooks({
	resolve(name, context, next) {
		if (name === '#lib/ipc/ssh.js') return { shortCircuit: true, url: new URL('../src/lib/ipc/ssh.ts', import.meta.url).href };
		if (mocks[name]) return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(mocks[name]) };
		return next(name, context);
	}
});
const { deployTo, sessionHost } = await import('../src/lib/sessions/key-deploy.ts');
const publicKey = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl';
const old = { immurok: false, fingerprint: 'SHA256:original' };
const hop = { host: 'jump.example.com', port: 22, username: 'jump', auth_method: { type: 'Agent', agent_key: old } };
const host = sessionHost({
	id: 'saved', kind: 'ssh', host: 'server.example.com', port: 22, username: 'user',
	auth_method: { type: 'Password', password: 'example' }, jump_chain: [hop]
});
for (const status of ['added', 'present']) {
	for (const refused of [false, true]) {
		const actions = [];
		const logins = [];
		globalThis.deploy = async (p) => {
			assert.equal(p.publicKey, publicKey);
			actions.push(p.action);
			return p.action === 'undo' ? { status: 'undone' } : { status, backup: 'backup' };
		};
		globalThis.ipc = async (cmd, p) => {
			if (cmd !== 'ssh_connect') return;
			logins.push(p);
			if (refused && p.deploymentKeyTest) throw new Error('device unavailable');
			return p.id;
		};
		const result = await deployTo(host, {
			isJump: () => false, onstep() {}, target: { kind: 'user', name: 'other' },
			op: { kind: 'immurok', publicKey }
		});
		assert.equal(result.result, refused ? 'failed' : status);
		assert.deepEqual(actions, ['add']);
		if (refused) assert.equal(result.reason, status === 'added' ? 'sshkeys.manual_cleanup' : 'sshkeys.deploy_fail_new_refused');
		assert.equal(logins.length, 2);
		const [original, test] = logins;
		assert.equal(original.deploymentKeyTest, false);
		assert.equal(original.password, 'example');
		assert.equal(test.deploymentKeyTest, true);
		assert.equal(test.deploymentImmurokKey, publicKey);
		assert.equal(test.authMethod, 'agent');
		assert.equal(test.username, 'other');
		assert.equal(test.password, undefined);
		assert.equal(test.keyId, null);
		assert.equal(test.agentKey, null);
		assert.deepEqual(test.jumpChain[0].agentKey, old);
	}
}
console.log('Immurok deployment verification and rollback passed');

const run = { isJump: () => false, onstep() {}, target: { kind: 'login' }, op: { kind: 'immurok', publicKey } };
let connections = 0;
let writes = 0;
globalThis.ipc = async (cmd) => { if (cmd === 'ssh_connect') connections++; };
globalThis.deploy = async () => { writes++; };
for (const isJump of [false, true]) {
	const skipped = await deployTo({ ...host, platform: 'mikrotik' }, { ...run, isJump: () => isJump });
	assert.equal(skipped.result, 'skipped');
	assert.equal(skipped.reason, 'sshkeys.deploy_blocked_immurok_routeros');
}
assert.equal(connections, 0);
assert.equal(writes, 0);

globalThis.ipc = async (cmd, p) => {
	if (cmd === 'ssh_connect' && p.deploymentKeyTest) throw new Error('touch timed out');
};
globalThis.deploy = async (p) => p.action === 'add' ? { status: 'added', backup: 'backup' } : { status: 'failed', code: 'conflict' };
const conflict = await deployTo({ ...host, platform: 'windows' }, run);
assert.equal(conflict.result, 'failed');
assert.equal(conflict.reason, 'sshkeys.deploy_fail_conflict');
console.log('RouterOS skipped before connection and rollback conflicts surfaced');

// A failed removal or rotation must never replay a POSIX backup. Even when
// cleanup was requested, keep the backup and surface its location.
for (const kind of ['remove', 'rotate', 'deploy']) {
	const actions = [];
	let logins = 0;
	globalThis.ipc = async (cmd) => {
		if (cmd === 'ssh_connect' && ++logins === (kind === 'rotate' ? 3 : 2)) throw new Error('login refused');
	};
	globalThis.deploy = async ({ action }) => {
		actions.push(action);
		return { status: action === 'add' ? 'added' : 'removed', file: '/keys', backup: '/keys.backup' };
	};
	const op = kind === 'rotate' ? { kind, oldKeyId: 'old', newKeyId: 'new' } : { kind, keyId: 'key' };
	const result = await deployTo(host, { ...run, dropBackups: true, op });
	assert.equal(result.reason, kind === 'deploy' ? 'sshkeys.manual_cleanup' : 'sshkeys.manual_restore');
	assert.equal(result.file, '/keys');
	assert.match(result.detail, /keys\.backup/);
	assert.deepEqual(actions, kind === 'rotate' ? ['add', 'remove'] : [kind === 'deploy' ? 'add' : 'remove']);
}
console.log('POSIX verification failures leave files and backups alone');

// A custom file cannot prove that sshd accepts the replacement. Neither
// an existing entry nor a newly added one authorizes removing the old key.
const custom = {
	...run, dropBackups: true, target: { kind: 'path', path: '/keys' },
	op: { kind: 'rotate', oldKeyId: 'old', newKeyId: 'new' }
};
for (const status of ['added', 'present']) {
	const actions = [];
	const steps = [];
	let logins = 0;
	globalThis.ipc = async (cmd) => { if (cmd === 'ssh_connect') logins++; };
	globalThis.deploy = async (p) => {
		actions.push([p.action, p.keyId, p.target]);
		return { status, file: '/keys', backup: '/keys.backup' };
	};
	const result = await deployTo(host, { ...custom, onstep: (_, r) => steps.push(r.state) });
	assert.equal(result.result, status === 'added' ? 'unverified' : 'present');
	assert.equal(result.file, '/keys');
	assert.equal(result.usesOldKey, undefined);
	assert.deepEqual(steps, ['connecting', 'adding', 'done']);
	const jump = await deployTo(host, { ...custom, isJump: () => true });
	assert.equal(jump.result, 'skipped');
	assert.equal(logins, 1);
	assert.deepEqual(actions, [['add', 'new', custom.target]]);
}
console.log('Custom-path rotation preserves the old key, jump hosts and backups');
