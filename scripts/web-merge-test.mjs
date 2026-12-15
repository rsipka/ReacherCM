/**
 * Tests how the web app puts a change made from an older copy of a vault
 * onto the copy there now (web/src/lib/merge.ts), in Node.
 *
 * Run: npm run web-merge:test
 */

import { rebase, mergeFields, ConflictError } from '../web/src/lib/merge.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const conflict = (fn) => {
	try {
		fn();
		return false;
	} catch (e) {
		return e instanceof ConflictError;
	}
};

const record = (fields, category = 'session') => ({ category, data: JSON.stringify(fields) });
const session = { id: 's1', name: 'web', kind: 'ssh', host: '10.0.0.5', notes: 'old notes', auth_method: { type: 'Password', password: 'a' } };
const base = new Map([['s1', record(session)], ['s2', record({ id: 's2', name: 'db', kind: 'ssh', host: '10.0.0.6' })]]);
const change = (fields, category = 'session', id = 's1') => ({ id, name: fields?.name ?? '', category, data: fields ? JSON.stringify(fields) : null });
const parsed = (c) => JSON.parse(c.data);

// Nobody else wrote: the change goes as it is.
{
	const c = change({ ...session, host: '10.0.0.7' });
	check('unchanged record: change goes as is', rebase([c], base, base)[0] === c);
}

// Another device edited the notes, the page edits the host.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, notes: 'new notes from the app' }));
	const [out] = rebase([change({ ...session, host: '10.0.0.7' })], base, current);
	check('other field edits are kept', parsed(out).notes === 'new notes from the app', out.data);
	check('own field edit is written', parsed(out).host === '10.0.0.7');
}

// Another device changed the password, the page renamed.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, auth_method: { type: 'Password', password: 'b' } }));
	const [out] = rebase([change({ ...session, name: 'web-1' })], base, current);
	check('a login changed elsewhere survives a rename', parsed(out).auth_method.password === 'b');
	check('the record name follows the merged name', out.name === 'web-1');
}

// Both changed the same field differently.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, host: '10.0.0.8' }));
	check('same field changed both ways conflicts', conflict(() => rebase([change({ ...session, host: '10.0.0.7' })], base, current)));
	check('same field changed the same way is fine', !conflict(() => rebase([change({ ...session, host: '10.0.0.8' })], base, current)));
}

// A field one side removed.
{
	const current = new Map(base);
	const { notes, ...rest } = session;
	current.set('s1', record(rest));
	const [out] = rebase([change({ ...session, host: '10.0.0.7' })], base, current);
	check('a field removed elsewhere stays removed', !('notes' in parsed(out)));
}

// Independent records.
{
	const current = new Map(base);
	current.set('s2', record({ id: 's2', name: 'db', kind: 'ssh', host: '10.0.0.99' }));
	const c = change({ ...session, host: '10.0.0.7' });
	check('another record changed elsewhere does not matter', rebase([c], base, current)[0] === c);
}

// Moved to the Trash or deleted elsewhere.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, trash: { at: 1 } }, 'trash'));
	check('editing a record moved to Trash conflicts', conflict(() => rebase([change({ ...session, host: '10.0.0.7' })], base, current)));
	const gone = new Map(base);
	gone.delete('s1');
	check('editing a deleted record conflicts', conflict(() => rebase([change({ ...session, host: '10.0.0.7' })], base, gone)));
	check('deleting a deleted record is fine', !conflict(() => rebase([change(null, '')], base, gone)));
	const edited = new Map(base);
	edited.set('s1', record({ ...session, host: '10.0.0.8' }));
	check('deleting a record changed elsewhere conflicts', conflict(() => rebase([change(null, '')], base, edited)));
}

// The page moves it to the Trash after another device edited the notes.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, notes: 'n2' }));
	const [out] = rebase([change({ ...session, trash: { at: 5 } }, 'trash')], base, current);
	check('trashing keeps the other edit', out.category === 'trash' && parsed(out).notes === 'n2' && parsed(out).trash.at === 5);
}

// Kind changed elsewhere.
{
	const current = new Map(base);
	current.set('s1', record({ ...session, kind: 'rdp', port: 3389 }));
	check('a kind changed elsewhere conflicts with any edit', conflict(() => rebase([change({ ...session, notes: 'x' })], base, current)));
}

// New records.
{
	const c = change({ id: 'n1', name: 'new' }, 'session', 'n1');
	check('a new record goes as is', rebase([c], base, base)[0] === c);
	const current = new Map(base);
	current.set('n1', record({ id: 'n1', name: 'other' }));
	check('a new record whose id is taken conflicts', conflict(() => rebase([c], base, current)));
}

// Key order does not count as a change.
check('key order is not a change', mergeFields({ a: { x: 1, y: 2 } }, { a: { y: 2, x: 1 } }, { a: { x: 1, y: 3 } })?.a?.y === 3);

// A folder's own record can be unchanged even though its children moved.
for (const [folder, item] of [['folder', 'session'], ['custom:credential_folder', 'credential']]) {
	const a = { id: 'a', name: 'A' };
	const b = { id: 'b', name: 'B' };
	const original = new Map([['row-a', record(a, folder)], ['b', record(b, folder)]]);
	const underB = change({ ...a, parent_id: 'b' }, folder, 'row-a');
	const dropA = change(null, '', 'row-a');
	const nested = new Map(original).set('b', record({ ...b, parent_id: 'a' }, folder));
	check(folder + ' concurrent cycle', conflict(() => rebase([underB], original, nested)));
	check(folder + ' concurrent subfolder', conflict(() => rebase([dropA], original, nested)));
	const occupied = new Map(original).set('child', record({ id: 'child', folder_id: 'a' }, item));
	check(folder + ' concurrent child', conflict(() => rebase([dropA], original, occupied)));
	const missing = new Map(original);
	missing.delete('b');
	check(folder + ' deleted destination', conflict(() => rebase([underB], original, missing)));
	check(item + ' deleted destination', conflict(() => rebase([change({ folder_id: 'b' }, item, 'new')], original, missing)));
	check(folder + ' valid move', rebase([underB], original, original).length === 1);
	check(folder + ' batch reparent', rebase([dropA, change(b, folder, 'b')], nested, nested).length === 2);
	check(folder + ' empty deletion', rebase([dropA], original, original).length === 1);
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
