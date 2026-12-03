/**
 * Tests which SSH key exchanges count as post-quantum, and the terminal
 * bar's mark for each `sshPqStatus` setting.
 *
 * Run: node scripts/pqc-test.mjs
 */

import { isDraftKex, isPqKex, pqMark, PQ_KEX_OFFERED } from '../src/lib/utils/pqc.ts';
import { PQ_ONLY_LINES } from '../src/lib/utils/sshAlgorithms.ts';

let failures = 0;
const check = (name, cond) => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}`);
	}
};

check('ML-KEM hybrid is post-quantum', isPqKex('mlkem768x25519-sha256'));
check('sntrup hybrid is post-quantum', isPqKex('sntrup761x25519-sha512'));
check('sntrup @openssh.com name too', isPqKex('sntrup761x25519-sha512@openssh.com'));
check('curve25519 is not', !isPqKex('curve25519-sha256'));
check('nothing known is not', !isPqKex(null) && !isPqKex(''));
check('NIST ML-KEM hybrids are', isPqKex('mlkem768nistp256-sha256') && isPqKex('mlkem1024nistp384-sha384'));
check('draft hybrids are marked, OpenSSH ones not', isDraftKex('mlkem1024nistp384-sha384') && !isDraftKex('mlkem768x25519-sha256'));
check('a look-alike is not', !isPqKex('mlkem768x25519-sha256-fake'));

check('show: pq mark', pqMark('mlkem768x25519-sha256', 'show') === 'pq');
check('show: nothing for classical', pqMark('curve25519-sha256', 'show') === null);
check('warn: classical mark', pqMark('curve25519-sha256', 'warn') === 'classical');
check('warn: pq mark', pqMark('sntrup761x25519-sha512@openssh.com', 'warn') === 'pq');
check('off: nothing', pqMark('mlkem768x25519-sha256', 'off') === null);
check('unknown kex: nothing even with warn', pqMark(null, 'warn') === null);

check('pq only line offers exactly what we speak', PQ_ONLY_LINES[0] === `KexAlgorithms ${PQ_KEX_OFFERED.join(',')}`);

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
