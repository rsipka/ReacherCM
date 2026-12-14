/**
 * Tests the web app's changes to many items at once (web/src/lib/bulk.ts):
 * bulk edit, moving into folders and order, moving to another vault, and
 * the Credentials list's folders, in Node.
 *
 * Run: npm run web-bulk:test
 */

import {
	applyPatch,
	appliesTo,
	canMoveFolder,
	deleteCredentialFolder,
	moveCredentials,
	moveToFolder,
	orderChanges,
	placeAt,
	planVaultMove,
	undoVaultMove,
	vaultMoveWrites,
	vaultMoveWritten
} from '../web/src/lib/bulk.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const data = (change) => JSON.parse(change.data);

const folders = [
	{ id: 'f1', name: 'Lab', parent_id: null, raw: { id: 'f1', credential_id: 'c1' } },
	{ id: 'f2', name: 'Web', parent_id: 'f1', raw: { id: 'f2' } },
	{ id: 'f3', name: 'Other', parent_id: null, raw: { id: 'f3' } }
];
const session = (id, raw = {}) => ({
	id,
	recordId: id,
	name: raw.name ?? id,
	folderId: raw.folder_id ?? null,
	tags: raw.tags ?? [],
	raw: { id, name: id, host: '10.0.0.5', username: 'root', auth_method: { type: 'Password', password: 'old' }, ...raw }
});

console.log('bulk edit');
{
	const own = session('s1').raw;
	const inLab = session('s2', { folder_id: 'f2' }).raw;
	check('username applies to an own login', appliesTo('username', own, folders));
	check('username skips a folder credential login', !appliesTo('username', inLab, folders));
	check('choosing own login makes username apply', appliesTo('username', inLab, folders, 'own'));
	check('domain only for RDP', !appliesTo('domain', own, folders) && appliesTo('domain', { kind: 'rdp' }, folders));

	const r = applyPatch(own, { password: 'new', tagsAdd: ['Web', 'db'], tagsRemove: ['PROD'], notes: { mode: 'append', text: 'two' } }, folders);
	check('password set', r.out.auth_method.password === 'new');
	check('old password kept in history', r.out.password_history?.[0]?.password === 'old');
	check('changed', r.changed);
	const tagged = applyPatch({ ...own, tags: ['prod', 'web'], notes: 'one\n' }, { tagsAdd: ['Web', 'db'], tagsRemove: ['PROD'], notes: { mode: 'append', text: 'two' } }, folders).out;
	check('tags removed and added without case', JSON.stringify(tagged.tags) === JSON.stringify(['web', 'db']), JSON.stringify(tagged.tags));
	check('notes appended on a new line', tagged.notes === 'one\ntwo');
	const skipped = applyPatch(inLab, { username: 'admin' }, folders);
	check('a field it does not take is skipped', !skipped.changed && skipped.skipped.includes('username'));
	const linked = applyPatch(inLab, { credential: 'own', username: 'admin' }, folders);
	check('own login then username', linked.out.credential_id === 'own' && linked.out.username === 'admin');
	const back = applyPatch({ ...own, credential_id: 'c9' }, { credential: null }, folders);
	check('folder credential choice drops the link', !('credential_id' in back.out));
	const personal = applyPatch(own, { credential: 'personal' }, folders, false);
	check('each person\'s own refused in the personal vault', personal.skipped.includes('credential') && !personal.changed);
	const fav = applyPatch(own, { favorite: false, tabColor: null }, folders);
	check('nothing to change is not written', !fav.changed);
}

console.log('folders and order');
{
	const a = session('a', { folder_id: 'f1', order: 0 });
	const b = session('b', { folder_id: 'f1', order: 1 });
	const c = session('c', { folder_id: 'f3', order: 0 });
	const moved = moveToFolder([a, c], 'f1');
	check('only those from another folder move', moved.length === 1 && moved[0].id === 'c');
	check('their old place goes', !('order' in data(moved[0])) && data(moved[0]).folder_id === 'f1');
	check('placeAt', placeAt(['a', 'b', 'x'], ['x'], 1).join() === 'a,x,b');
	const ordered = orderChanges([a, b, c], ['c', 'a', 'b'], 'f1');
	check('order written where it changed', ordered.map((x) => `${x.id}:${data(x).order}`).join() === 'c:0,a:1,b:2', ordered.map((x) => x.id).join());
	check('folder not into itself', !canMoveFolder(folders, 'f1', 'f2') && canMoveFolder(folders, 'f2', 'f3') && canMoveFolder(folders, 'f1', null));
}

console.log('move to another vault');
{
	const cred = { id: 'c1', name: 'lab', username: 'admin', auth_method: { type: 'Password', password: 'x' }, password_history: [{ password: 'y', replaced_at: 1 }], folder_id: 'cf' };
	const from = {
		id: 'v1',
		personal: true,
		folders,
		sessions: [],
		credentials: new Map([['c1', cred]]),
		tagStyles: [{ name: 'prod', shape: 'circle', color: 'red' }]
	};
	const to = { id: 'v2', folders: [{ id: 'g1', name: 'Shared', parent_id: null, raw: { id: 'g1' } }], sessions: [], credentials: new Map(), tagStyles: [] };
	const s = session('s1', { folder_id: 'f2', order: 3, tags: ['prod'], host_keys: [{ k: 1 }], jump_chain: [{ host: 'j', credential_id: 'c1' }] });
	const plan = planVaultMove([{ vault: from, session: s }], to, 'g1', true);
	const written = plan.target.filter((c) => c.category === 'session').map(data)[0];
	const copies = plan.target.filter((c) => c.category === 'credential').map(data);
	check('one copy of the credential, reused for the jump host', copies.length === 1 && plan.copied === 1);
	check('copy leaves history and folder behind, names the vault', !copies[0].password_history && !copies[0].folder_id && copies[0].vault_id === 'v2');
	check('folder credential carried as a link', written.credential_id === copies[0].id && written.jump_chain[0].credential_id === copies[0].id);
	check('session moved as stored', written.host_keys?.length === 1 && written.folder_id === 'g1' && !('order' in written) && written.vault_id === 'v2');
	check('removed from the old vault', plan.sources.get('v1')?.[0]?.data === null);
	check('tag looks carried', plan.target.some((c) => c.category === 'custom:tag_styles' && data(c).styles[0].name === 'prod'));

	const unlinked = planVaultMove([{ vault: from, session: session('s2', { credential_id: 'c1', username: '' }) }], to, null, false);
	const u = data(unlinked.target[0]);
	check('without copying the link goes, username kept', !u.credential_id && u.username === 'admin' && unlinked.unlinked === 1);
	const same = planVaultMove([{ vault: to, session: s }], to, null, true);
	check('already there: skipped', same.skipped === 1 && same.target.length === 0);
	const back = planVaultMove([{ vault: to, session: session('s3', { vault_id: 'v2' }) }], from, null, true);
	check('into the personal vault: no vault id', !('vault_id' in data(back.target[0])));

	// An id the target already holds is never overwritten.
	const taken = { ...to, records: new Map([['s1', { category: 'session', data: '{}' }]]) };
	const blocked = planVaultMove([{ vault: from, session: s }], taken, null, true);
	check('occupied id: not moved', blocked.taken === 1 && blocked.moved === 0 && blocked.target.length === 0 && !blocked.sources.size);
	const inTrash = { ...to, records: new Map([['s1', { category: 'trash', data: '{}' }]]) };
	check('occupied by a trashed record too', planVaultMove([{ vault: from, session: s }], inTrash, null, true).taken === 1);

	// Undo: a failed source takes out only its own sessions and the copies
	// nobody else links to.
	const other = { ...from, id: 'v3', credentials: new Map([['c1', cred], ['c9', { ...cred, id: 'c9', name: 'other' }]]) };
	const batch = planVaultMove(
		[
			{ vault: from, session: session('a1', { credential_id: 'c1' }) },
			{ vault: other, session: session('b1', { credential_id: 'c1' }) },
			{ vault: other, session: session('b2', { credential_id: 'c9' }) }
		],
		to,
		null,
		true
	);
	const ids = (cs) => cs.map((c) => c.id).sort().join();
	const c1copy = batch.groups.get('v1').created[0];
	const c9copy = batch.groups.get('v3').created[0];
	check('copies tracked per source', batch.groups.get('v1').created.length === 1 && batch.groups.get('v3').created.length === 1 && batch.groups.get('v3').uses.has(c1copy));
	// The target as the move left it.
	const after = new Map(batch.target.map((c) => [c.id, { category: c.category, data: c.data }]));
	const undoB = undoVaultMove(batch, new Set(['v3']), after).changes;
	check('undo of one source keeps a copy another moved session uses', ids(undoB) === [c9copy, 'b1', 'b2'].sort().join() && undoB.every((c) => c.data === null), ids(undoB));
	const undoA = undoVaultMove(batch, new Set(['v1']), after).changes;
	check('undo keeps a copy a later source still uses', ids(undoA) === 'a1', ids(undoA));
	const undoAll = undoVaultMove(batch, new Set(['v1', 'v3']), after).changes;
	check('undo of all takes every copy out', ids(undoAll) === [c1copy, c9copy, 'a1', 'b1', 'b2'].sort().join());

	// Another device changed a copy, or linked a credential copy, meanwhile: kept.
	const edited = new Map(after);
	const b1 = JSON.parse(after.get('b1').data);
	edited.set('b1', { category: 'session', data: JSON.stringify({ ...b1, notes: 'theirs' }) });
	edited.set('x9', { category: 'session', data: JSON.stringify({ id: 'x9', credential_id: c9copy }) });
	const partial = undoVaultMove(batch, new Set(['v3']), edited);
	check('changed copy and newly linked credential kept', ids(partial.changes) === 'b2' && partial.kept === 2, ids(partial.changes) + ' kept=' + partial.kept);
	check('base for the undo is what the move wrote', vaultMoveWrites(batch).get('b1').data === after.get('b1').data && !vaultMoveWrites(batch).has('tag-styles'));

	// Was the target written by this move?
	const reordered = new Map([...after].map(([id, r]) => [id, { ...r, data: JSON.stringify(Object.fromEntries(Object.entries(JSON.parse(r.data)).reverse())) }]));
	check('written: all there as written (key order aside)', vaultMoveWritten(batch, reordered) === true);
	check('written: nothing there', vaultMoveWritten(batch, new Map()) === false);
	check('written: someone else wrote that id', vaultMoveWritten(batch, edited) === null);
	const some = new Map(after);
	some.delete('a1');
	check('written: only some there', vaultMoveWritten(batch, some) === null);
}

console.log('credential folders');
{
	const vault = {
		id: 'v2',
		folders: [],
		sessions: [],
		tagStyles: [],
		credentials: new Map([
			['c1', { id: 'c1', name: 'a', folder_id: 'x' }],
			['c2', { id: 'c2', name: 'b' }]
		]),
		credentialRecords: new Map([['c1', 'c1'], ['c2', 'c2']]),
		credentialFolders: [
			{ id: 'x', recordId: 'x', name: 'X', parent_id: 'p', raw: { id: 'x', name: 'X', parent_id: 'p' } },
			{ id: 'y', recordId: 'y', name: 'Y', parent_id: 'x', raw: { id: 'y', name: 'Y', parent_id: 'x' } },
			{ id: 'p', recordId: 'p', name: 'P', parent_id: null, raw: { id: 'p', name: 'P' } }
		]
	};
	const del = deleteCredentialFolder(vault, 'x');
	check('subfolder moves up', del.some((c) => c.id === 'y' && data(c).parent_id === 'p'));
	check('credential moves up', del.some((c) => c.id === 'c1' && data(c).folder_id === 'p'));
	check('folder record deleted', del.some((c) => c.id === 'x' && c.data === null));
	const top = moveCredentials(vault, ['c1', 'c2'], null);
	check('to the top drops folder_id', top.length === 1 && !('folder_id' in data(top[0])));
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nAll passed');
