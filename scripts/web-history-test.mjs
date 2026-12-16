// Run after npm run web:wasm. Real desktop fixture, Wasm capture and vault
// crypto, with an in-memory relay that only receives encrypted envelopes.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { setTimeout as sleep } from 'node:timers/promises';

const file = path => readFileSync(new URL('../' + path, import.meta.url));
async function wasm(name) {
	const path = 'web/src/wasm/reachercm_' + name;
	const mod = await import('../' + path + '.js');
	await mod.default({ module_or_path: file(path + '_bg.wasm') });
	return mod;
}
const { WebIdentity } = await wasm('vault_reader');
const { WebCommandCapture } = await wasm('web_ssh');
const fixture = JSON.parse(file('src-tauri/crates/vault-reader/tests/fixture.json'));
const bundle = JSON.parse(Buffer.from(fixture.bundle, 'base64'));
bundle.header[5].t = '"Private"';
bundle.members = [];
const vaultId = bundle.header[0].t;
// Fixture owner's key sealed under "fixture" using Identity::unlock parameters.
const identity = WebIdentity.unlock(fixture.owner.user_uuid, fixture.owner.salt,
	'3L65Gj7yDivsk4QEF+Ba2xaiSTYwQS/Mo+AlOmB3+cL4BB0CUZxuAza3qm/S2CtA',
	Buffer.alloc(24).toString('base64'), 'E75P6uryBMf9M1j8nAByGIHRdCeBKCJ+xnTzf3/pe20=', 'fixture');
const bytes = Buffer.from(JSON.stringify(bundle));
assert.throws(() => identity.historyKey(bytes, 'wrong-vault'));
globalThis.$state = x => x;
registerHooks({
	resolve(name, context, next) {
		if (name === '#lib/terminal/broadcast.js') return next(new URL('../src/lib/terminal/broadcast.ts', import.meta.url).href, context);
		if (name === './auth' || name === './vault') return {
			shortCircuit: true,
			url: 'data:text/javascript,export const api=globalThis.api,fetchBundle=globalThis.fetchBundle'
		};
		return next(name, context);
	}
});
const records = [];
let conflict = true, pending, posts = 0;
// Deliberately ignore cancellation like a stalled token refresh or body
// decoder. The queue must advance even before the transport returns.
let stall, stalledSignal, releaseLate;
function hold(signal) {
	stall = null;
	stalledSignal = signal;
	return new Promise(resolve => releaseLate = resolve);
}
globalThis.fetchBundle = async (_, { signal }) => {
	if (stall === 'bundle') await hold(signal);
	return new Response(bytes);
};
globalThis.api = async (url, init) => {
	assert(url.startsWith('/api/v1/vaults/' + vaultId + '/terminal-history'));
	const cursor = { revision: records.length, anchor: records.length ? 'a'.repeat(32) : '' };
	if (init.method !== 'POST') {
		assert.equal(Number(new URL(url, 'http://fixture').searchParams.get('after')) <= records.length, true);
		if (stall === 'page') return { ok: true, json: async () => {
			await hold(init.signal);
			return { records: [], cursor: { revision: 999, anchor: 'b'.repeat(32) }, has_more: false };
		} };
		return Response.json({ cursor, records: records.slice(Number(new URL(url, 'http://fixture').searchParams.get('after'))), has_more: false });
	}
	if (stall === 'post') {
		await hold(init.signal);
		return new Response(null, { status: 409 });
	}
	posts++;
	const body = JSON.parse(init.body);
	assert.deepEqual(body.cursor, cursor);
	assert(!/uptime|sensitive|synthetic/.test(init.body));
	if (conflict) {
		conflict = false;
		return new Response(null, { status: 409 });
	}
	if (pending) {
		await new Promise((release, reject) => {
			pending({ signal: init.signal, release });
			init.signal.addEventListener('abort', () => reject(Error('closed')), { once: true });
		});
	}
	records.push(...body.records);
	return Response.json({});
};
const h = await import('../web/src/lib/history.svelte.ts');
const { cancelHistoryRuns } = await import('../web/src/lib/history-runs.ts');
const b = await import('../web/src/lib/broadcast.svelte.ts');
const unlock = () => h.setHistorySource({ identity, vaultId });
unlock();
const policy = { historyMode: 'commands', historySync: true, historyPatternsKnown: true, historyPatterns: ['sensitive'] };
assert.equal(h.beginHistory({ ...policy, historyMode: 'off' }, true), null);
assert.equal(h.beginHistory(policy, true, 'off'), null);
assert.equal(h.beginHistory(policy, true, 'unknown'), null);
assert.equal(h.beginHistory({ ...policy, historyPatternsKnown: false }, true).sync, false);
assert.equal(h.beginHistory(policy, false).sync, false);
assert.throws(() => identity.historyKey(Buffer.from(fixture.bundle, 'base64'), vaultId));
assert.throws(() => new WebCommandCapture([], ['['], true));
function shell(id, prefs = policy) {
	const run = h.beginHistory(prefs, true);
	const c = new WebCommandCapture([], prefs.historyPatterns, run.sync);
	const output = text => {
		for (const e of JSON.parse(c.output(100, text))) {
			if (e.kind === 'command') run.command({ ...e, sessionId: id, name: id, host: 'synthetic' });
		}
	};
	function typed(data) { c.input(100, Buffer.from(data)); }
	b.registerTerminal(id, { typed });
	return { typed, output, eof: run.eof, close() { run.close(); c.free(); } };
}
const prompt = '\x1b[?2004hfixture$ ';
const local = shell('local', { ...policy, historySync: false });
local.output(prompt);
local.typed('local-only\r');
local.output('local-only\r\n');
assert.equal(h.searchCommands('local-only', null).length, 1);
local.close();
const recall = shell('recall');
recall.output('plain$ ');
recall.typed('echo sensitive\r');
recall.output('echo sensitive\r\n');
assert.equal(h.searchCommands('echo', 'recall')[0].command.text, 'echo ••••');
await sleep(20);
assert.equal(posts, 0);
recall.close();
const a = shell('a'), d = shell('d', { ...policy, historyMode: 'output' });
for (const [prefix, echo] of [['Password: ', 'secret'], ['unknown: ', 'secret'], [prompt, ''], ['\x1b[?1049h', 'secret']]) {
	a.output(prefix);
	a.typed('secret\r');
	a.output(echo + '\r\n\x1b[?1049l');
}
await sleep(20);
assert.equal(posts, 0);
b.toggleBroadcast('a');
b.toggleBroadcast('d');
a.output(prompt);
d.output(prompt);
a.typed('uptime sensitive\r');
b.broadcastTyped('a', 'uptime sensitive\r');
for (const tab of [a, d]) tab.output('uptime sensitive\r\n');
for (let i = 0; i < 100 && records.length < 2; i++) await sleep(10);
assert.equal(records.length, 2);
assert.equal(posts, 3);
await h.refreshSynced();
assert.equal(h.searchCommands('uptime', null)[0].count, 2);
h.setHistorySource(null);
unlock();
await h.refreshSynced();
for (const id of ['a', 'd']) assert.equal(h.searchCommands('uptime', id)[0].count, 1);
assert.deepEqual(h.searchCommands('sensitive', null), []);
assert.deepEqual(h.searchCommands('local-only', null), []);
const osc = new WebCommandCapture(['known-secret'], [], true);
osc.output(1, 'custom> \x1b]133;B\x07');
osc.input(2, Buffer.from('echo known-secret\r'));
const [event] = JSON.parse(osc.output(3, 'echo known-secret\r\n'));
assert.equal(event.redacted, true);
assert.equal(event.text, 'echo ••••');
osc.free();
const closed = shell('closed');
closed.output(prompt);
closed.typed('closed\r');
closed.output('closed\r\n');
closed.close();
await sleep(20);
assert.equal(posts, 3);
async function waiting(id) {
	const tab = shell(id);
	const started = new Promise(resolve => pending = resolve);
	tab.output(prompt);
	tab.typed('uptime\r');
	tab.output('uptime\r\n');
	const request = await started;
	pending = null;
	return { tab, ...request };
}
const completed = await waiting('completed');
const drain = completed.tab.eof();
await sleep(20);
assert(!completed.signal.aborted);
completed.release();
await drain;
assert.equal(records.length, 3);
completed.tab.close();

for (const reason of ['explicit', 'policy', 'timeout']) {
	const item = await waiting(reason);
	const done = item.tab.eof();
	if (reason === 'explicit') item.tab.close();
	if (reason === 'policy') cancelHistoryRuns();
	await done;
	assert(item.signal.aborted);
	if (reason !== 'explicit') item.tab.close();
	assert.equal(records.length, 3);
}
const { tab, signal } = await waiting('pending');
const locked = tab.eof();
h.setHistorySource(null);
assert(signal.aborted);
await locked;
unlock();
tab.output(prompt);
tab.typed('stale\r');
tab.output('stale\r\n');
await sleep(20);
assert.equal(posts, 8);
assert.deepEqual(h.searchCommands('', null), []);
for (const s of [a, d, tab]) s.close();
function submit(id) {
	const pane = shell(id);
	pane.output(prompt);
	pane.typed('uptime\r');
	pane.output('uptime\r\n');
	return pane;
}
for (const phase of ['bundle', 'page', 'post']) {
	unlock();
	stall = phase;
	stalledSignal = null;
	const before = records.length;
	const first = submit('stalled');
	const second = submit('next');
	for (let i = 0; i < 260 && records.length === before; i++) await sleep(50);
	assert(stalledSignal?.aborted, phase);
	assert.equal(records.length, before + 1, phase);
	await h.refreshSynced();
	assert.equal(h.searchCommands('uptime', 'next').length, 1);
	assert.equal(h.searchCommands('uptime', 'stalled').length, 1); // Local only.
	unlock();
	await h.refreshSynced();
	assert.equal(h.searchCommands('uptime', 'stalled').length, 0);
	releaseLate();
	await sleep(20);
	await h.refreshSynced();
	assert.equal(h.historyState.error, '');
	assert.equal(records.length, before + 1);
	first.close();
	second.close();
}
h.setHistorySource(null);
identity.free();
console.log('Web history round-trip, policy, masking, broadcast, conflict, EOF, close, policy, lock and stalled relay recovery passed');
