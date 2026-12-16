// Exercise the web preference lifecycle against modern and legacy Sync responses.
import assert from 'node:assert/strict';
import { createServer } from 'vite';

const storage = new Map();
globalThis.localStorage = { getItem: (key) => storage.get(key), setItem: (key, value) => storage.set(key, value) };
globalThis.document = { documentElement: { dataset: {} } };
let snapshot = { revision: 2, supported: ['compactLayout'], values: {} };
const writes = [];
globalThis.fixtureApi = async (path, init) => {
	assert.equal(path, '/api/v1/preferences');
	if (!snapshot) return new Response(null, { status: 404 });
	if (init) {
		const patch = JSON.parse(init.body);
		assert.equal(patch.revision, snapshot.revision);
		writes.push(patch.changes);
		Object.assign(snapshot.values, patch.changes);
		snapshot.revision++;
	}
	return Response.json(snapshot);
};
const server = await createServer({
	configFile: 'web/vite.config.ts',
	server: { middlewareMode: true, ws: false, hmr: false, watch: null },
	plugins: [{
		name: 'fixture-sync',
		enforce: 'pre',
		resolveId(id, importer) {
			if (id === './auth' && importer?.endsWith('/prefs.svelte.ts')) return '\0fixture-sync';
		},
		load(id) {
			if (id === '\0fixture-sync') return 'export const api = globalThis.fixtureApi';
		}
	}]
});
try {
	const { prefs, resetPrefs, fetchPrefs, usePrefs, savePrefs } = await server.ssrLoadModule('/src/lib/prefs.svelte.ts');
	async function unlock() {
		resetPrefs();
		await usePrefs(await fetchPrefs());
	}
	await unlock();
	assert.equal(prefs.compactLayout, false);
	await savePrefs({ compactLayout: true });
	assert.deepEqual(writes.pop(), { compactLayout: 'true' });
	await unlock();
	assert.equal(prefs.compactLayout, true);

	snapshot = { revision: 3, values: {} };
	await unlock();
	assert.equal(prefs.compactLayout, false);
	await savePrefs({ compactLayout: true, fontSize: 18 });
	assert.deepEqual(writes.pop(), { fontSize: '18' });
	await unlock();
	assert.equal(prefs.compactLayout, true);
	snapshot = null;
	await unlock();
	await savePrefs({ compactLayout: false });
	await unlock();
	assert.equal(prefs.compactLayout, false);
	assert.equal(writes.length, 0);
	console.log('Compact layout passed for shared, legacy and unavailable preference endpoints.');
} finally {
	await server.close();
}
