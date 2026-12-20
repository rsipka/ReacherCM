// Exercise platform gating, search and the existing per-device preference without an agent.
import assert from 'node:assert/strict';
import { get } from 'svelte/store';

for (const [platform, userAgent, supported] of [
	['Linux x86_64', 'WebKitGTK', true],
	['Linux aarch64', 'Android', false],
	['MacIntel', 'Macintosh', false],
	['Win32', 'Windows', false]
]) {
	Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { platform, userAgent } });
	const path = '../src/lib/components/settings/';
	const { isPageId } = await import(path + 'settings-pages.ts?' + platform);
	const { searchSettings } = await import(path + 'settings-index.ts?' + platform);
	assert.equal(isPageId('immurok'), supported);
	const search = (query, mobile = false) => searchSettings(query, key => key, page => page, mobile);
	const results = search('immurok');
	assert.equal(results.length, supported ? 4 : 0);
	assert.deepEqual(
		results.filter(row => row.page === 'security').map(row => row.label),
		supported ? ['security.im_unlock'] : []
	);
	assert.equal(search('immurok password')[0]?.page, supported ? 'pwmanagers' : undefined);
	assert.equal(search('immurok deploy').length, supported ? 1 : 0);
	assert.equal(search('immurok', true).length, 0);
}

const key = 'ssh.immurok.autoDetect';
const values = new Map([[key, 'off']]);
globalThis.localStorage = {
	getItem: name => values.get(name) ?? null,
	setItem: (name, value) => values.set(name, value)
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
delete globalThis.localStorage;
setAutoDetect(false);
assert.equal(get(autoDetect), false);
console.log('Immurok settings passed');
