/**
 * Tests the web file manager's copy, move and delete (web/src/lib/files/
 * ops.ts) on folder trees kept in memory, in Node.
 *
 * Run: npm run web-files:test
 */

import { destination, transfer, removeTree, Conflict, SameItem, IntoItself, NoFolder, FolderInTheWay, TooBig } from '../web/src/lib/files/ops.ts';
import { MAX_TRANSFER, normalize } from '../web/src/lib/files/fs.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};

/** A folder tree in memory: path -> Uint8Array (file) or null (folder). */
let clock = 1000;
class MemFs {
	kind = 'remote';
	/** `files`, or another MemFs: a second connection to the same server. */
	constructor(files = {}) {
		if (files instanceof MemFs) {
			this.items = files.items;
			this.times = files.times;
			return;
		}
		this.items = new Map([['/', null]]);
		this.times = new Map();
		for (const [path, text] of Object.entries(files)) this.put(path, text);
	}
	put(path, text) {
		const parts = path.split('/').filter(Boolean);
		for (let i = 1; i < parts.length; i++) this.items.set('/' + parts.slice(0, i).join('/'), null);
		this.items.set(path, text === null ? null : new TextEncoder().encode(text));
		this.times.set(path, clock++);
	}
	text(path) {
		const data = this.items.get(path);
		return data ? new TextDecoder().decode(data) : data;
	}
	children(path) {
		const prefix = path === '/' ? '/' : path + '/';
		return [...this.items.keys()].filter((p) => p !== path && p.startsWith(prefix) && !p.slice(prefix.length).includes('/'));
	}
	async home() {
		return '/';
	}
	async list(path) {
		path = normalize(path);
		if (this.items.get(path) !== null) throw new Error(`${path}: not a folder`);
		return this.children(path).map((p) => {
			const data = this.items.get(p);
			return { name: p.slice(p.lastIndexOf('/') + 1), dir: data === null, link: false, size: data?.length ?? 0, mtime: null };
		});
	}
	async stat(path) {
		path = normalize(path);
		if (!this.items.has(path)) return null;
		const data = this.items.get(path);
		return { dir: data === null, link: false, size: data?.length ?? 0, mtime: this.times.get(path) ?? null };
	}
	async isDir(path) {
		return this.items.get(normalize(path)) === null;
	}
	async read(path) {
		this.onRead?.(normalize(path));
		const data = this.items.get(normalize(path));
		if (!data) throw new Error(`${path}: not a file`);
		return data;
	}
	async write(path, data) {
		path = normalize(path);
		if (this.items.get(path) === null) throw new Error(`${path}: is a folder`);
		const dir = path.slice(0, path.lastIndexOf('/')) || '/';
		if (this.items.get(dir) !== null) throw new Error(`${dir}: no such folder`);
		this.items.set(path, data);
		this.times.set(path, clock++);
	}
	async create(path, data) {
		this.onCreate?.(normalize(path));
		if (this.items.has(normalize(path))) throw new Conflict(path);
		await this.write(path, data);
	}
	async mkdir(path) {
		path = normalize(path);
		if (this.items.has(path)) throw new Error(`${path}: exists`);
		this.items.set(path, null);
	}
	async remove(path, dir) {
		path = normalize(path);
		if (dir && this.children(path).length) throw new Error(`${path}: not empty`);
		this.items.delete(path);
		this.times.delete(path);
	}
	async rename(from, to, replace) {
		from = normalize(from);
		to = normalize(to);
		if (this.items.has(to) && !replace) throw new Error(`${to}: exists`);
		for (const p of [...this.items.keys()]) {
			if (p === from || p.startsWith(from + '/')) {
				const data = this.items.get(p);
				const time = this.times.get(p);
				this.items.delete(p);
				this.items.set(to + p.slice(from.length), data);
				this.times.set(to + p.slice(from.length), time);
			}
		}
	}
}

const entry = (fs, path) => {
	const data = fs.items.get(path);
	return { name: path.slice(path.lastIndexOf('/') + 1), dir: data === null, link: false, size: data?.length ?? 0, mtime: null };
};
const yes = () => true;
const no = () => false;
const throwsAs = async (cls, work) => {
	try {
		await work();
		return false;
	} catch (e) {
		return e instanceof cls;
	}
};

console.log('destination (the F5/F6 target text)');
check('a name alone stays in the source folder', JSON.stringify(destination('b.txt', '/src', '/dst')) === JSON.stringify({ here: true, dir: '/src', name: 'b.txt' }));
check('an absolute path goes to the other side', JSON.stringify(destination('/dst/x/c.txt', '/src', '/other')) === JSON.stringify({ here: false, dir: '/dst/x', name: 'c.txt' }));
check('a folder path keeps the names', JSON.stringify(destination('/dst/', '/src', '/other')) === JSON.stringify({ here: false, dir: '/dst' }));
check('a relative path starts in the other folder', destination('sub/n.txt', '/src', '/dst')?.dir === '/dst/sub');
check('nothing typed', destination('  ', '/a', '/b') === undefined);

console.log('copy across two trees');
{
	const a = new MemFs({ '/src/a.txt': 'A', '/src/dir/b.txt': 'B', '/src/dir/deep/c.txt': 'C' });
	const b = new MemFs({ '/dst/keep.txt': 'K' });
	const result = await transfer({ from: a, fromDir: '/src', items: [entry(a, '/src/a.txt'), entry(a, '/src/dir')], to: b, toDir: '/dst', move: false, confirmOverwrite: no });
	check('copies files and folders', b.text('/dst/a.txt') === 'A' && b.text('/dst/dir/deep/c.txt') === 'C', JSON.stringify([...b.items.keys()]));
	check('leaves the source', a.text('/src/a.txt') === 'A');
	check('reports what went', result.done.join() === 'a.txt,dir');
}

console.log('copy under a new name, and onto an existing file');
{
	const a = new MemFs({ '/src/a.txt': 'new' });
	const b = new MemFs({ '/dst/a.txt': 'old', '/dst/z.txt': 'old' });
	let asked = null;
	const declined = await transfer({ from: a, fromDir: '/src', items: [entry(a, '/src/a.txt')], to: b, toDir: '/dst', move: false, confirmOverwrite: (names) => ((asked = names), false) });
	check('asks before overwriting', asked?.join() === 'a.txt' && declined.declined && b.text('/dst/a.txt') === 'old');
	await transfer({ from: a, fromDir: '/src', items: [entry(a, '/src/a.txt')], to: b, toDir: '/dst', move: false, confirmOverwrite: yes });
	check('overwrites when allowed', b.text('/dst/a.txt') === 'new');
	await transfer({ from: a, fromDir: '/src', items: [entry(a, '/src/a.txt')], to: b, toDir: '/dst', name: 'renamed.txt', move: false, confirmOverwrite: no });
	check('copies under the typed name', b.text('/dst/renamed.txt') === 'new');
}

console.log('move');
{
	const a = new MemFs({ '/src/a.txt': 'A', '/src/dir/b.txt': 'B' });
	const b = new MemFs({ '/dst/x': null });
	await transfer({ from: a, fromDir: '/src', items: [entry(a, '/src/a.txt'), entry(a, '/src/dir')], to: b, toDir: '/dst', move: true, confirmOverwrite: no });
	check('across trees: copied, then removed from the source', b.text('/dst/dir/b.txt') === 'B' && !a.items.has('/src/dir') && !a.items.has('/src/a.txt'));
	const one = new MemFs({ '/s/a.txt': 'A', '/s/b.txt': 'B' });
	await transfer({ from: one, fromDir: '/s', items: [entry(one, '/s/a.txt')], to: one, toDir: '/s', name: 'c.txt', move: true, confirmOverwrite: no });
	check('within one tree: a rename', one.text('/s/c.txt') === 'A' && !one.items.has('/s/a.txt'));
	await transfer({ from: one, fromDir: '/s', items: [entry(one, '/s/c.txt')], to: one, toDir: '/s', name: 'b.txt', move: true, confirmOverwrite: yes });
	check('a rename onto a file replaces it after asking', one.text('/s/b.txt') === 'A' && !one.items.has('/s/c.txt'));
}

console.log('refused before anything is done');
{
	const a = new MemFs({ '/s/a.txt': 'A', '/s/dir/x.txt': 'X', '/s/f': 'file' });
	const copy = (items, toDir, extra = {}) => transfer({ from: a, fromDir: '/s', items, to: a, toDir, move: false, confirmOverwrite: yes, ...extra });
	check('a copy onto itself', await throwsAs(SameItem, () => copy([entry(a, '/s/a.txt')], '/s')));
	check('a folder into itself', await throwsAs(IntoItself, () => copy([entry(a, '/s/dir')], '/s/dir')));
	check('a folder that is not there', await throwsAs(NoFolder, () => copy([entry(a, '/s/a.txt')], '/nope')));
	check('a file where a folder of that name is', await throwsAs(FolderInTheWay, () => copy([entry(a, '/s/a.txt')], '/s', { name: 'dir' })));
	const big = new MemFs({ '/s/big.bin': '' });
	big.items.set('/s/big.bin', { length: MAX_TRANSFER + 1 });
	check('a file too big for the page', await throwsAs(TooBig, () => transfer({ from: big, fromDir: '/s', items: [entry(big, '/s/big.bin')], to: a, toDir: '/s', move: false, confirmOverwrite: yes })));
	check('and nothing changed', a.items.size === 6);
}

console.log('two connections to one server (two tabs)');
{
	const a = new MemFs({ '/s/a.txt': 'A', '/s/dir/x.txt': 'X', '/t/keep': null });
	const b = new MemFs(a);
	const move = (items, toDir, extra = {}) => transfer({ from: a, fromDir: '/s', items, to: b, toDir, move: true, confirmOverwrite: yes, ...extra });
	check('a move onto itself is refused', await throwsAs(SameItem, () => move([entry(a, '/s/a.txt')], '/s')));
	check('and the file is still there', a.text('/s/a.txt') === 'A');
	check('a folder into itself is refused', await throwsAs(IntoItself, () => move([entry(a, '/s/dir')], '/s/dir')));
	await move([entry(a, '/s/a.txt')], '/t');
	check('a move elsewhere is a rename', a.text('/t/a.txt') === 'A' && !a.items.has('/s/a.txt'));
	check('no probe file is left', ![...a.items.keys()].some((p) => p.includes('reachercm-probe')), [...a.items.keys()].join());
}

console.log('nested files that would be replaced');
{
	const a = new MemFs({ '/s/dir/x.txt': 'new', '/s/dir/sub/y.txt': 'new', '/s/dir/z.txt': 'new' });
	const b = new MemFs({ '/d/dir/x.txt': 'old', '/d/dir/sub/y.txt': 'old' });
	let asked = null;
	const declined = await transfer({ from: a, fromDir: '/s', items: [entry(a, '/s/dir')], to: b, toDir: '/d', move: false, confirmOverwrite: (names) => ((asked = names), false) });
	check('the prompt names nested files', asked?.join() === 'dir/x.txt,dir/sub/y.txt', asked?.join());
	check('saying no changes nothing', declined.declined && b.text('/d/dir/x.txt') === 'old' && !b.items.has('/d/dir/z.txt'));
	// A file that appears at the target after the check stops the copy.
	a.onRead = (p) => {
		if (p === '/s/dir/sub/y.txt') b.put('/d/dir/z.txt', 'theirs');
	};
	const c = await transfer({ from: a, fromDir: '/s', items: [entry(a, '/s/dir')], to: b, toDir: '/d', move: false, confirmOverwrite: yes }).catch((e) => e);
	check('a file that appeared after the check stops the copy', c instanceof Conflict, String(c));
	// One that appears while its source is being read is not overwritten either.
	const src = new MemFs({ '/s/n.txt': 'mine' });
	const dst = new MemFs({ '/d': null });
	src.onRead = () => dst.put('/d/n.txt', 'theirs');
	const during = await transfer({ from: src, fromDir: '/s', items: [entry(src, '/s/n.txt')], to: dst, toDir: '/d', move: true, confirmOverwrite: yes }).catch((e) => e);
	check('a file that appeared during the read is not replaced', during instanceof Conflict && dst.text('/d/n.txt') === 'theirs' && src.text('/s/n.txt') === 'mine');
	check('and is not overwritten', b.text('/d/dir/z.txt') === 'theirs');
}

console.log('a move deletes only what it copied, unchanged');
{
	const a = new MemFs({ '/s/dir/x.txt': 'X', '/s/dir/y.txt': 'Y' });
	const b = new MemFs({ '/d': null });
	a.onRead = (p) => {
		if (p === '/s/dir/y.txt') {
			a.put('/s/dir/late.txt', 'new file');
			a.put('/s/dir/x.txt', 'changed after copy');
		}
	};
	// The same size and time as when copied, other bytes: still kept.
	const sameTick = new MemFs({ '/s/f.txt': 'AAAA' });
	sameTick.onRead = (p) => {
		if (p === '/s/f.txt' && !sameTick.edited) {
			sameTick.edited = true;
			const time = sameTick.times.get(p);
			sameTick.afterCopy = () => {
				sameTick.items.set(p, new TextEncoder().encode('BBBB'));
				sameTick.times.set(p, time);
			};
		}
	};
	const target = new MemFs({ '/d': null });
	target.onCreate = () => sameTick.afterCopy?.();
	const st = await transfer({ from: sameTick, fromDir: '/s', items: [entry(sameTick, '/s/f.txt')], to: target, toDir: '/d', move: true, confirmOverwrite: yes });
	check('a same-size edit in the same time tick is kept, not deleted', sameTick.text('/s/f.txt') === 'BBBB' && st.kept === 1, `${sameTick.text('/s/f.txt')} kept=${st.kept}`);
	check('no hidden move file is left', ![...sameTick.items.keys()].some((p) => p.includes('.moving')));
	const r = await transfer({ from: a, fromDir: '/s', items: [entry(a, '/s/dir')], to: b, toDir: '/d', move: true, confirmOverwrite: yes });
	check('copied what was there', b.text('/d/dir/x.txt') === 'X' && b.text('/d/dir/y.txt') === 'Y');
	check('a file created meanwhile stays', a.text('/s/dir/late.txt') === 'new file');
	check('a file changed after its copy stays', a.text('/s/dir/x.txt') === 'changed after copy');
	check('an unchanged copied file goes', !a.items.has('/s/dir/y.txt'));
	check('the folder stays, not empty', a.items.get('/s/dir') === null && r.kept > 0, String(r.kept));
}

console.log('delete');
{
	const a = new MemFs({ '/s/dir/x.txt': 'X', '/s/dir/sub/y.txt': 'Y', '/s/keep.txt': 'K' });
	await removeTree(a, '/s/dir', true);
	check('a folder with all it holds', [...a.items.keys()].join() === '/,/s,/s/keep.txt', [...a.items.keys()].join());
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nAll passed');
