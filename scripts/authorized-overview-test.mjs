/**
 * Tests the many-servers authorized keys overview: keys grouped across
 * servers, vault matches, order, and the summary counts.
 *
 * Run: node scripts/authorized-overview-test.mjs
 */

import { groupKeys, algoLabel, keyName, overviewCounts, publicLine, entryCount } from '../src/lib/sessions/authorized-overview.ts';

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
const report = (files, supported = true) => ({ supported, user: 'admin', source: 'sshd-T', keysCommand: null, files, warnings: [] });
const file = (path, entries) => ({ path, mode: '600', exists: true, readable: true, entries, warnings: [] });

const servers = [
	{ id: 's1', name: 'web1', address: 'admin@web1.example.com', state: 'done', report: report([file('/home/admin/.ssh/authorized_keys', [entry(1, 'A', 'laptop'), entry(2, 'B', 'ci')])]) },
	{ id: 's2', name: 'web2', address: 'admin@10.0.0.2', state: 'done', report: report([file('/home/admin/.ssh/authorized_keys', [entry(1, 'A', 'old-laptop'), entry(2, 'A', 'laptop')]), file('/home/admin/.ssh/authorized_keys2', [entry(1, 'C', null)])]) },
	{ id: 's3', name: 'sw', address: 'admin@10.0.0.3', state: 'done', report: report([], false) },
	{ id: 's4', name: 'db', address: 'admin@10.0.0.4', state: 'failed', reason: 'x' },
	{ id: 's5', name: 'fw', address: 'admin@10.0.0.5', state: 'skipped', reason: 'y' },
	{ id: 's6', name: 'odd', address: 'admin@10.0.0.6', state: 'done', report: report([file('/x', [entry(1, null, 'broken', { key: null })])]) }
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
check('entry count', entryCount(servers[1].report) === 3 && entryCount(undefined) === 0);

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
