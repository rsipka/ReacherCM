/**
 * Tests how the web app's session list orders sessions (web/src/lib/order.ts):
 * the list's sort, a folder's own sort, when moving is allowed, Move up/down,
 * a folder's "Sort sessions" record and "Sort by name once", in Node.
 *
 * Run: npm run web-order:test
 */

import { canReorder, folderSortChange, sortByNameChanges, sortIn, sortList, stepChanges } from '../web/src/lib/order.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const data = (change) => JSON.parse(change.data);
const ids = (list) => list.map((s) => s.id).join(',');

const session = (id, name, host, order = null, folderId = null) => ({
	id,
	recordId: id,
	name,
	host,
	port: 22,
	order,
	folderId,
	tags: [],
	raw: { id, name, host, folder_id: folderId, ...(order === null ? {} : { order }) }
});

const list = [session('a', 'web10', '10.0.0.3', 2), session('b', 'web2', '10.0.0.1', 0), session('c', 'db', '10.0.0.2', 1), session('d', 'new', '10.0.0.9')];

console.log('\nList sort');
check('saved order: placed first, unplaced after', ids(sortList(list, 'default')) === 'b,c,a,d', ids(sortList(list, 'default')));
check('name: numbers read as numbers', ids(sortList(list, 'name')) === 'c,d,b,a', ids(sortList(list, 'name')));
check('host', ids(sortList(list, 'host')) === 'b,c,a,d', ids(sortList(list, 'host')));
check('recent: used lately first, newest first, rest in saved order', ids(sortList(list, 'recent', ['d', 'a'])) === 'd,a,b,c', ids(sortList(list, 'recent', ['d', 'a'])));
check('recent with no history = saved order', ids(sortList(list, 'recent', [])) === 'b,c,a,d');

console.log('\nFolder sort');
check('follows the list when unset', ids(sortIn(list, null, 'name')) === 'c,d,b,a');
check('saved order wins over the list', ids(sortIn(list, 'manual', 'name')) === 'b,c,a,d');
check('by name wins over the list', ids(sortIn(list, 'name', 'recent', ['a'])) === 'c,d,b,a');
check('by host', ids(sortIn(list, 'host', 'name')) === 'b,c,a,d');

console.log('\nWhen moving is allowed');
check('list in saved order, folder follows it', canReorder(null, 'default', false));
check('list by name, folder follows it: no', !canReorder(null, 'name', false));
check('folder in saved order, list by name: yes', canReorder('manual', 'name', false));
check('folder by host: no', !canReorder('host', 'default', false));
check('searching: no', !canReorder('manual', 'default', true));

console.log('\nMove up / down');
const shown = sortList(list, 'default');
const down = stepChanges(shown, 'b', 1, null);
check('down numbers the whole list', down.map((c) => `${c.id}=${data(c).order}`).join(',') === 'c=0,b=1,d=3', down.map((c) => `${c.id}=${data(c).order}`).join(','));
check('up at the top: nothing', stepChanges(shown, 'b', -1, null).length === 0);
check('down at the bottom: nothing', stepChanges(shown, 'd', 1, null).length === 0);

console.log('\nFolder sort record');
const folder = { id: 'f1', recordId: 'f1', name: 'Lab', parent_id: null, raw: { id: 'f1', name: 'Lab', icon: 'server', session_sort: 'name' } };
const byHost = data(folderSortChange(folder, 'host'));
check('sets session_sort, keeps the rest', byHost.session_sort === 'host' && byHost.icon === 'server' && folderSortChange(folder, 'host').category === 'folder');
check('follow the list removes it', !('session_sort' in data(folderSortChange(folder, null))));

console.log('\nSort by name once');
const folders = [
	{ id: 'f1', name: 'Lab', parent_id: null, raw: {} },
	{ id: 'f2', name: 'Web', parent_id: 'f1', raw: {} },
	{ id: 'f3', name: 'Hosts', parent_id: 'f1', session_sort: 'host', raw: {} },
	{ id: 'f4', name: 'Other', parent_id: null, raw: {} }
];
const inFolders = [
	session('s1', 'zeta', 'h1', 0, 'f1'),
	session('s2', 'alpha', 'h2', 1, 'f1'),
	session('s3', 'web10', 'h3', null, 'f2'),
	session('s4', 'web9', 'h4', null, 'f2'),
	session('s5', 'b', 'h5', 0, 'f3'),
	session('s6', 'a', 'h6', 1, 'f3'),
	session('s7', 'b', 'h7', 0, 'f4'),
	session('s8', 'a', 'h8', 1, 'f4')
];
const sorted = sortByNameChanges(folders, inFolders, 'f1');
const orders = Object.fromEntries(sorted.map((c) => [c.id, data(c).order]));
check('folder and subfolders by name', orders.s2 === 0 && orders.s1 === 1 && orders.s4 === 0 && orders.s3 === 1, JSON.stringify(orders));
check('a folder sorted by host on its own is left alone', !('s5' in orders) && !('s6' in orders));
check('folders outside are left alone', !('s7' in orders) && !('s8' in orders));
check('sessions stay in their folder', sorted.every((c) => data(c).folder_id === inFolders.find((s) => s.id === c.id).folderId));

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nAll passed');
