// Exercise the browser's real load, conditional write and tree logic with
// a deterministic HTTP transport and a JSON stand-in for the Wasm codec.
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

registerHooks({
	resolve(specifier, context, next) {
		const mocks = {
			'./auth': 'export const api = (...args) => globalThis.testApi(...args)',
			'./wasm': 'export const reader = null, readerError = e => e.message',
			'../../../src/lib/i18n': 'export const t = key => key'
		};
		if (specifier in mocks) return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(mocks[specifier]) };
		if (specifier === './vault' || specifier === './merge') return next(specifier + '.ts', context);
		if (specifier === '#lib/sessions/folder-tree.js') return next(new URL('../src/lib/sessions/folder-tree.ts', import.meta.url).href, context);
		return next(specifier, context);
	}
});
const { load, openView } = await import('../web/src/lib/vault.ts');
const { write, deleteChange } = await import('../web/src/lib/edit.ts');
const { buildTree } = await import('../web/src/lib/tree.ts');
globalThis.localStorage = { getItem: () => 'test' };
const decode = (bytes) => JSON.parse(new TextDecoder().decode(bytes));
const identity = {
	openVault: decode,
	openOrganizationVault: decode,
	editVault(bytes, changes) {
		const opened = decode(bytes);
		opened.items = opened.items.filter((item) => !changes.some((c) => c.id === item.id));
		opened.items.push(...changes.filter((c) => c.data !== null));
		return new TextEncoder().encode(JSON.stringify(opened));
	}
};
const folder = { id: 'a', category: 'folder', data: JSON.stringify({ id: 'a', name: 'A' }) };
const original = { info: { name: 'Private' }, items: [folder] };
const grants = ['a', 'b', 'c', 'd'].map((id) => ({ id, role: 'viewer', key_epoch: 1 }));
const transfer = {
	identity: { internal_vault_ids: { __personal__: 'private' } },
	organizations: grants.slice(0, 3).map(({ id }) => ({ organization: 'team', vault: id, owner: 'key' }))
};
let active = 0;
let peak = 0;
const downloads = [];
globalThis.testApi = async (path, init) => {
	if (path.endsWith('/organizations')) return Response.json([{ id: 'team', name: 'Team' }]);
	if (path.endsWith('/vaults')) return Response.json(grants);
	assert.equal(init.headers.get('X-Reacher-Vault-History'), '1');
	downloads.push(path);
	peak = Math.max(peak, ++active);
	await new Promise((resolve) => setTimeout(resolve, path.includes('/a/') ? 20 : 1));
	active--;
	if (path.includes('/b/')) return new Response(null, { status: 503 });
	return Response.json(original);
};
const views = await load(identity, transfer);
assert.equal(peak, 2);
assert.equal(downloads.length, 4);
assert.deepEqual(views.map((v) => v.id), ['private', 'a', 'b', 'c', 'd']);
assert.equal(views[1].readOnly, true);
assert.equal(views[2].error, 'web.vault_download_failed');
assert.equal(views[3].source.organization.owner, 'key');
assert.equal(views[4].error, 'web.vault_not_approved');

const personal = views[0];
let gets = 0;
let puts = 0;
let retry = false;
globalThis.testApi = async (path, init) => {
	assert.equal(path, personal.source.path);
	if (init.method === 'PUT') {
		puts++;
		assert.equal(init.headers['If-Match'], '"revision"');
		return new Response(null, { status: retry ? 412 : 204 });
	}
	gets++;
	const items = [...original.items];
	if (retry && puts) items.push({ id: 'child', category: 'session', data: JSON.stringify({ folder_id: 'a' }) });
	return Response.json({ ...original, items }, { headers: { ETag: '"revision"' } });
};
const saved = await write(identity, personal, [deleteChange('a')]);
assert.equal(openView(identity, personal.id, personal.source, saved).folders.length, 0);
assert.deepEqual([gets, puts], [1, 1]);

// The retry must see the newly nonempty folder and stop before a second PUT.
retry = true;
gets = puts = 0;
await assert.rejects(write(identity, personal, [deleteChange('a')]), { key: 'web.edit_conflict' });
assert.deepEqual([gets, puts], [2, 1]);

const folders = [{ id: 'a' }, { id: 'b', parent_id: 'a' }, { id: 'c', parent_id: 'd' }, { id: 'd', parent_id: 'c' }];
assert.deepEqual(buildTree(folders, []).roots.map((n) => n.folder.id), ['a', 'c', 'd']);
const tree = buildTree(folders, [{ folderId: 'b' }], () => true);
assert.equal(tree.roots.length, 1);
assert.equal(tree.roots[0].children[0].total, 1);
console.log('Vault loading, saves, retries and search passed');
