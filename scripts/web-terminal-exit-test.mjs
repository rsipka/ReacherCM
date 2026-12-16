import assert from 'node:assert/strict';
import { terminalExit } from '../web/src/lib/terminal-exit.ts';

assert.equal(terminalExit('ssh', 0, true), 'close');
assert.equal(terminalExit('ssh', 0, false), 'ended');
for (const enabled of [true, false]) {
	for (const status of [1, 255, null, undefined, '0', 'connection reset']) {
		assert.equal(terminalExit('ssh', status, enabled), 'disconnected');
	}
	for (const reason of [null, 'connection reset', 0]) {
		assert.equal(terminalExit('telnet', reason, enabled), 'disconnected');
	}
}
console.log('Web terminal exit handling passed');
