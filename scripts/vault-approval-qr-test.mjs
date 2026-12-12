/**
 * Tests the vault approval QR code in Node.
 *
 * Run: npm run vault-approval-qr:test
 */

import { approvalQr, parseApprovalQr, sameSyncAccount } from '../src/lib/sync/vault-approval-qr.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};

const id = 'A'.repeat(42) + '_';
const account = { server: 'https://sync.example.com/', username: 'alex' };

const v2 = parseApprovalQr(approvalQr(id, account));
check('version 2 keeps the id', v2?.id === id);
check('version 2 names the account', v2?.account?.server === account.server && v2?.account?.username === 'alex');
check('an odd username survives', parseApprovalQr(approvalQr(id, { ...account, username: 'a&b=c?d' }))?.account?.username === 'a&b=c?d');
check('version 1 still reads', parseApprovalQr(`reachercm-vault-approve1:${id}`)?.id === id);
check('version 1 has no account', parseApprovalQr(`reachercm-vault-approve1:${id}`)?.account === null);
check('without an account the code is version 1', approvalQr(id, null) === `reachercm-vault-approve1:${id}`);
check('a short id is refused', parseApprovalQr('reachercm-vault-approve2:abc') === null);
check('another QR is refused', parseApprovalQr('https://example.com') === null);
check('trailing slash and case do not matter', sameSyncAccount(account, { server: 'https://SYNC.example.com', username: 'alex' }));
check('another server differs', !sameSyncAccount(account, { server: 'https://sync.example.org', username: 'alex' }));
check('another port differs', !sameSyncAccount(account, { server: 'https://sync.example.com:8443', username: 'alex' }));
check('another user differs', !sameSyncAccount(account, { server: account.server, username: 'sam' }));

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nAll passed');
