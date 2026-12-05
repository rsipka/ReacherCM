/**
 * Tests the many-servers authorized keys overview: keys grouped across
 * servers, vault matches, order, and the summary counts.
 *
 * Run: node scripts/authorized-overview-test.mjs
 */

import { groupKeys, algoLabel, keyName, overviewCounts, publicLine, entryCount, spotsRead, removeUserFor } from '../src/lib/sessions/authorized-overview.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const entry = (line, fp, comment, extra = {}) => ({
	line,
	options: null,
	algo: 'ssh-ed25519',
	fingerprint: fp,
	bits: null,
	comment,
	key: fp ? `ssh-ed25519 AAAA${fp}` : null,
	warnings: [],
	...extra
});
const report = (files, supported = true, user = 'admin') => ({ supported, user, source: 'sshd-T', keysCommand: null, files, warnings: [] });
const file = (path, entries) => ({ path, mode: '600', exists: true, readable: true, entries, warnings: [] });

const servers = [
	{ id: 's1', name: 'web1', address: 'admin@web1.example.com', state: 'done', supported: true, login: 'admin', reports: [report([file('/home/admin/.ssh/authorized_keys', [entry(1, 'A', 'laptop'), entry(2, 'B', 'ci')])])] },
	{ id: 's2', name: 'web2', address: 'admin@10.0.0.2', state: 'done', supported: true, login: 'admin', reports: [report([file('/home/admin/.ssh/authorized_keys', [entry(1, 'A', 'old-laptop'), entry(2, 'A', 'laptop')]), file('/home/admin/.ssh/authorized_keys2', [entry(1, 'C', null)])])] },
	{ id: 's3', name: 'sw', address: 'admin@10.0.0.3', state: 'done', supported: false, reports: [] },
	{ id: 's4', name: 'db', address: 'admin@10.0.0.4', state: 'failed', reason: 'x' },
	{ id: 's5', name: 'fw', address: 'admin@10.0.0.5', state: 'skipped', reason: 'y' },
	{ id: 's6', name: 'odd', address: 'admin@10.0.0.6', state: 'done', supported: true, login: 'admin', reports: [report([file('/x', [entry(1, null, 'broken', { key: null })])])] }
];
const vault = [{ id: 'k1', name: 'My laptop', fingerprint: 'A' }];

const groups = groupKeys(servers, vault);
const by = (id) => groups.find((g) => g.id === id);
check('one group per key, lines without a key left out', eq(groups.map((g) => g.id).sort(), ['A', 'B', 'C']), JSON.stringify(groups.map((g) => g.id)));
check('same count sorted by name', eq(groups.slice(1).map((g) => g.id), ['C', 'B']));
check('key on most servers first', groups[0].id === 'A' && eq(groups[0].servers, ['s1', 's2']));
check('every place kept, servers once', groups[0].places.length === 3 && groups[0].servers.length === 2);
check('most used comment first', eq(groups[0].comments, ['laptop', 'old-laptop']));
check('vault match by fingerprint', groups[0].vault?.id === 'k1' && !by('B').vault);
check('name: vault name, comment, then fingerprint', keyName(groups[0]) === 'My laptop' && keyName(by('B')) === 'ci' && keyName(by('C')) === 'C');
check('second file counted', by('C').places[0].file === '/home/admin/.ssh/authorized_keys2');

const c = overviewCounts(servers, groups);
check('counts', eq(c, { read: 3, failed: 2, skipped: 1, keys: 3, foreign: 2 }), JSON.stringify(c));

check('algo labels', algoLabel({ algo: 'ssh-rsa', bits: 4096 }) === 'RSA 4096' && algoLabel({ algo: 'ecdsa-sha2-nistp384', bits: null }) === 'ECDSA nistp384' && algoLabel({ algo: 'sk-ssh-ed25519@openssh.com', bits: null }) === 'sk-ssh-ed25519');
check('public line', publicLine({ key: 'ssh-ed25519 AAAA', comment: 'x y' }) === 'ssh-ed25519 AAAA x y' && publicLine({ key: 'k', comment: null }) === 'k' && publicLine({ key: null, comment: 'c' }) === null);
check('entry count', entryCount(servers[1].reports) === 3 && entryCount(undefined) === 0);

check('places know the user', groups[0].places.every((p) => p.user === 'admin') && eq(groups[0].spots, [{ serverId: 's1', user: 'admin' }, { serverId: 's2', user: 'admin' }]));
check('login user own file: remove targets login', removeUserFor(groups[0], servers) === null);

// Every user read as root: one report per user.
const multi = [
	{ id: 'm1', name: 'm1', address: 'root@10.0.0.7', login: 'root', state: 'done', supported: true, via: 'root', reports: [
		report([file('/root/.ssh/authorized_keys', [entry(1, 'A', 'laptop')])], true, 'root'),
		report([file('/home/deploy/.ssh/authorized_keys', [entry(1, 'A', 'laptop'), entry(2, 'D', 'ci')])], true, 'deploy')
	] },
	{ id: 'm2', name: 'm2', address: 'ops@10.0.0.8', login: 'ops', state: 'done', supported: true, via: 'sudo', reports: [
		report([file('/home/deploy/.ssh/authorized_keys', [entry(1, 'D', 'ci')])], true, 'deploy')
	] }
];
const mg = groupKeys(multi, vault);
const D = mg.find((g) => g.id === 'D');
const A = mg.find((g) => g.id === 'A');
check('spots per user', eq(A.spots, [{ serverId: 'm1', user: 'root' }, { serverId: 'm1', user: 'deploy' }]) && eq(A.servers, ['m1']), JSON.stringify(A.spots));
check('table columns: each user on each server', eq(spotsRead(multi).map((x) => `${x.user}@${x.serverId}`), ['root@m1', 'deploy@m1', 'deploy@m2']));
check('another user only: remove targets that user', removeUserFor(D, multi) === 'deploy');
check('several users: remove targets login', removeUserFor(A, multi) === null);
check('entry count over users', entryCount(multi[0].reports) === 3);

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
