import assert from 'node:assert/strict';
import { automaticAgent } from '../web/src/lib/agent-choice.ts';

const initial = (plan, agents) => automaticAgent(plan, agents, 'initial');
const first = { id: 'a', online: true };
const second = { id: 'b', online: true };
const offline = { ...second, online: false };
const plain = { agent: null };
const saved = { agent: { id: second.id, name: 'Saved' } };

assert.equal(initial(plain, [first]), first);
for (const agents of [[], [offline], [first, second], [first, offline]]) {
	assert.equal(initial(plain, agents), undefined);
}
assert.equal(initial(saved, [first, second]), second);
assert.equal(initial(saved, [first]), undefined);
assert.equal(initial(saved, [first, offline]), undefined);
assert.equal(initial({ ...plain, wireguardSkipped: true }, [first]), undefined);
// A failed, then B became the only registration. Retry is discovery only.
assert.equal(automaticAgent(plain, [second], 'refresh'), undefined);
assert.equal(automaticAgent(saved, [second], 'refresh'), undefined);
console.log('Web Link agent selection passed');

// Exercise the real route planner without loading browser storage or WASM.
// A pinned session must be refused before the browser derives a login.
const { registerHooks } = await import('node:module');
const wasm = '../wasm/reachercm_web_ssh.js';
const { readFileSync } = await import('node:fs');
const sshUrl = new URL('../web/src/lib/ssh.ts', import.meta.url);
const wasmNames = readFileSync(sshUrl, 'utf8').match(/^import init, \{([^}]+)\}/m)[1].split(',').map((name) => name.trim());
const mocks = {
	'./auth': 'export const api = null, server = null',
	'./store': '',
	'./unlocked-keys': 'export const keepPassphrase = null, keptPassphrase = null',
	[wasm]: 'export default null; export const ' + wasmNames.map((name) => name + '=null').join(',')
};
const hooks = registerHooks({
	resolve(name, context, next) {
		if (/\/web\/src\/lib\/(route|ssh)\.ts$/.test(context.parentURL ?? '')) {
			if (Object.hasOwn(mocks, name)) return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(mocks[name]) };
			if (name === './ssh' || name.endsWith('/agent-key-ref')) return next(name + '.ts', context);
		}
		return next(name, context);
	}
});
const { plan } = await import('../web/src/lib/route.ts');
const { setPersonalLogins } = await import('../web/src/lib/ssh.ts');
const { agentKeyRef, parseAgentKeyRef } = await import('../src/lib/sessions/agent-key-ref.ts');
hooks.deregister();
const target = { raw: { kind: 'ssh', host: 'example.com' }, credentials: new Map() };
assert.equal(plan(target, () => undefined).port, 22);
for (const immurok of [false, true]) {
	const pinned = { ...target, raw: { ...target.raw, ssh_options: { agent_key: { immurok, fingerprint: 'SHA256:test' } } } };
	const via = { ...target, raw: { ...target.raw, route: [{ type: 'ssh', session_id: 'jump' }] } };
	assert.throws(() => plan(pinned, () => undefined), /web\.ssh_pinned_desktop/);
	assert.throws(() => plan(via, () => pinned), /web\.ssh_pinned_desktop/);
}
console.log('Web SSH agent pin enforcement passed');


// Real saved login resolution: direct, folder, personal and jump references.
const pin = { immurok: true, fingerprint: 'SHA256:' + 'a'.repeat(43) };
const ref = agentKeyRef(pin);
assert.deepEqual(parseAgentKeyRef(ref), pin);
assert.equal(parseAgentKeyRef('@reacher-agent:immurok:bad'), null);
const credential = { username: 'test', auth_method: { type: 'Key', key_id: ref } };
const linked = { ...target, credentials: new Map([['hardware', credential]]) };
const pinnedError = /web\.ssh_pinned_desktop/;
assert.throws(() => plan({ ...linked, raw: { ...target.raw, credential_id: 'hardware' } }, () => undefined), pinnedError);
assert.throws(() => plan({ ...linked, raw: { ...target.raw, folder_id: 'child' }, folders: new Map([
	['child', { parent_id: 'parent' }], ['parent', { credential_id: 'hardware' }]
]) }, () => undefined), pinnedError);
assert.throws(() => plan({ ...linked, raw: { ...target.raw, jump_chain: [{ host: 'jump.example.com', credential_id: 'hardware' }] } }, () => undefined), pinnedError);
assert.throws(() => plan({ ...target, raw: { ...target.raw, route: [{ type: 'ssh', session_id: 'saved' }] } },
	() => ({ ...linked, raw: { ...target.raw, credential_id: 'hardware' } })), pinnedError);
setPersonalLogins(new Map([['hardware', credential]]), new Map([['personal-session', 'hardware']]));
assert.throws(() => plan({ ...target, raw: { ...target.raw, id: 'personal-session', credential_id: 'personal' } }, () => undefined), pinnedError);
assert.equal(plan({ ...linked, raw: { ...target.raw, credential_id: 'own', folder_id: 'f' },
	folders: new Map([['f', { credential_id: 'hardware' }]]) }, () => undefined).port, 22);
console.log('Web linked SSH agent key references passed');
