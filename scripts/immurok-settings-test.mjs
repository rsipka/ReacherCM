// Exercise platform gating, search and the existing per-device preference without an agent.
import assert from 'node:assert/strict';
import { get } from 'svelte/store';

for (const [platform, userAgent, supported] of [
	['Linux x86_64', 'WebKitGTK', true],
	['Linux aarch64', 'Android', false],
	['MacIntel', 'Macintosh', true],
	['iPad', 'iPad', false],
	['Win32', 'Windows', true]
]) {
	Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { platform, userAgent } });
	const path = '../src/lib/components/settings/';
	const { isPageId } = await import(path + 'settings-pages.ts?' + platform);
	const { searchSettings } = await import(path + 'settings-index.ts?' + platform);
	assert.equal(isPageId('immurok'), supported);
	const search = (query, mobile = false) => searchSettings(query, key => key, page => page, mobile);
	const results = search('immurok');
	assert.equal(results.length, supported ? 5 : 0);
	assert.deepEqual(
		results.filter(row => row.page === 'security').map(row => row.label),
		supported ? ['security.im_unlock'] : []
	);
	for (const query of ['immurok battery', 'immurok firmware', 'immurok diagnostics', 'immurok pairing']) {
		assert.deepEqual(search(query).map(row => [row.page, row.label]),
			supported ? [['immurok', 'settings.immurok_status']] : []);
	}
	if (supported) {
		assert.equal(search('immurok diagnostics')[0].desc, platform === 'MacIntel'
			? 'settings.immurok_mac_status' : 'settings.immurok_status_desc');
	}
	assert.equal(search('immurok password')[0]?.page, supported ? 'pwmanagers' : undefined);
	assert.equal(search('immurok agent')[0]?.page, supported ? 'immurok' : undefined);
	assert.equal(search('immurok deploy').length, supported ? 1 : 0);
	assert.equal(search('immurok', true).length, 0);
}

const key = 'ssh.immurok.autoDetect';
const values = new Map([[key, 'off']]);
globalThis.localStorage = {
	getItem: name => values.get(name) ?? null,
	setItem: (name, value) => values.set(name, value),
	removeItem: name => values.delete(name)
};
const { autoDetect, setAutoDetect } = await import('../src/lib/state/immurok.ts');
assert.equal(get(autoDetect), false);
const seen = [];
const unsubscribe = autoDetect.subscribe(value => seen.push(value));
setAutoDetect(true);
assert.equal(values.get(key), 'on');
setAutoDetect(false);
assert.deepEqual(seen, [false, true, false]);
unsubscribe();
values.clear();
assert.equal(get(autoDetect), true);
const { preferredFirst, readPreferred, savePreferred } = await import('../src/lib/state/immurok-otp.ts');
const choices = ['one', 'two', 'three'].map((id, index) => ({ id, account: { index, name: 'Private ' + id, service: 'SSH' } }));
assert.equal(savePreferred(null, 'two'), false);
assert.equal(savePreferred('login-A', 'two'), true);
assert.deepEqual([...values.values()], ['two']);
assert.equal(readPreferred('login-B'), null);
assert.equal(readPreferred(null), null);
assert.deepEqual(preferredFirst(choices, readPreferred('login-A')), [choices[1], choices[0], choices[2]]);
assert.equal(choices[0].id, 'one');
const named = choices.map(({ id, account }) => ({ id, account: { ...account, index: null, service: '' } }));
assert.deepEqual(preferredFirst([named[2], named[0], named[1]], readPreferred('login-A')), [named[1], named[2], named[0]]);
assert.equal(preferredFirst(choices, 'missing'), choices);
assert.equal(savePreferred('login-A', null), true);
assert.equal(readPreferred('login-A'), null);
delete globalThis.localStorage;
assert.equal(readPreferred('login-A'), null);
assert.equal(savePreferred('login-A', 'one'), false);
setAutoDetect(false);
assert.equal(get(autoDetect), false);
console.log('Immurok settings passed');
