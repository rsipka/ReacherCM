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
const mocks = {
	'./auth': 'export const server = null',
	'./unlocked-keys': 'export const keepPassphrase = null, keptPassphrase = null',
	'./ssh': `
		export class SshError extends Error {}
		export const checkHostKey = null, connectTcp = null, hostPort = null,
			trustHostKey = null, wasmError = null, WebSsh = null, WebTcp = null;
		export function savedLogin() { throw new Error('unexpected login'); }
	`
};
const hooks = registerHooks({
	resolve(name, context, next) {
		if (name === './ssh-credential') return next('./ssh-credential.ts', context);
		if (context.parentURL?.endsWith('/web/src/lib/route.ts') && Object.hasOwn(mocks, name)) {
			return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(mocks[name]) };
		}
		return next(name, context);
	}
});
const { plan } = await import('../web/src/lib/route.ts');
hooks.deregister();
const target = { raw: { kind: 'ssh', host: 'example.com' }, credentials: new Map() };
assert.equal(plan(target, () => undefined).port, 22);
for (const immurok of [false, true]) {
	const pinned = { ...target, raw: { ...target.raw, ssh_options: { agent_key: { immurok, fingerprint: 'SHA256:test' } } } };
	const via = { ...target, raw: { ...target.raw, route: [{ type: 'ssh', session_id: 'jump' }] } };
	assert.throws(() => plan(pinned, () => undefined), /web\.ssh_pinned_desktop/);
	assert.throws(() => plan(via, () => pinned), /web\.ssh_pinned_desktop/);
}
const { setPersonalLogins } = await import('../web/src/lib/ssh-credential.ts');
const credential = { auth_method: { type: 'Agent', agent_key: { immurok: true, fingerprint: 'SHA256:test' } } };
const credentials = new Map([['key', credential]]);
const folders = new Map([['folder', { credential_id: 'key' }]]);
setPersonalLogins(credentials, new Map([['mine', 'key']]));
for (const fields of [
	{ credential_id: 'key' },
	{ folder_id: 'folder' },
	{ id: 'mine', credential_id: 'personal' },
	{ jump_chain: [{ host: 'jump.example.com', credential_id: 'key' }] }
]) {
	const linked = { raw: { ...target.raw, ...fields }, credentials, folders };
	assert.throws(() => plan(linked, () => undefined), /web\.ssh_pinned_desktop/);
}
assert.equal(plan({ raw: { ...target.raw, folder_id: 'folder', credential_id: 'own' }, credentials, folders }, () => undefined).port, 22);
console.log('Web SSH agent pin enforcement passed');

const { credentialSelection, withCredentialLogin } = await import('../web/src/lib/login.ts');
for (const agent_key of [undefined, { immurok: true, fingerprint: 'SHA256:test' }, { immurok: false, fingerprint: 'SHA256:other' }]) {
	const original = { name: 'Before', auth_method: { type: 'Agent', ...(agent_key ? { agent_key } : {}) } };
	const selection = credentialSelection(original.auth_method);
	assert.equal(selection, '@kept');
	const renamed = withCredentialLogin({ ...original, name: 'After' }, selection, '', false);
	assert.deepEqual(renamed, { ...original, name: 'After' });
	assert.deepEqual(withCredentialLogin(original, '', '', false).auth_method, { type: 'Password' });
}
console.log('Web agent credential renames passed');
