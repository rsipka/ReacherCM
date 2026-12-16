import assert from 'node:assert/strict';
import { mock } from 'node:test';
import { setImmediate } from 'node:timers/promises';
import { monitor, monitoringWanted, readStats } from '../web/src/lib/monitoring.ts';

assert.equal(monitoringWanted('linux', null, true), true);
assert.equal(monitoringWanted('windows', null, true), false);
assert.equal(monitoringWanted('idrac', null, true), false);
assert.equal(monitoringWanted('linux', false, true), false);
assert.equal(monitoringWanted('windows', true, false), true);

const linux = [
	'cpu 10 0 20 60 10',
	'lo: 100 0 0 0 0 0 0 0 200 0\neth0: 20 0 0 0 0 0 0 0 40 0',
	'MemTotal: 100 kB\nMemAvailable: 30 kB',
	'/dev/sda 100 50 50 50% /',
	'admin pts/2 10.0.0.8 0.00s bash\nREACH_USERS_OK\nREACH_END'
].join('\nREACH_SECTION\n');
const first = readStats(linux, false, 1000);
assert.equal(first.cpu, undefined);
assert.equal(first.down, undefined);
assert.equal(first.rx, 20);
assert.equal(first.ram, 70);
assert.equal(first.disk, 50);
assert.deepEqual(first.users, ['admin@pts/2 (10.0.0.8)']);
const next = readStats(linux.replace('10 0 20 60 10', '60 0 20 90 30')
	.replace('eth0: 20', 'eth0: 220').replace('40 0', '540 0'), false, 3000, first);
assert.equal(next.cpu, 50);
assert.equal(next.down, 100);
assert.equal(next.up, 250);
assert.equal(readStats(linux, false, 4000, next).up, undefined);
assert.equal(readStats(linux.replace('REACH_USERS_OK', ''), false, 0).users, undefined);
assert.equal(readStats(linux.replace('MemAvailable: 30 kB', 'MemFree: 10 kB\nBuffers: 20 kB\nCached: 15 kB'), false, 0).ram, 55);
assert.throws(() => readStats('bad command', false, 0));
assert.throws(() => readStats('x'.repeat(65536) + linux, false, 0));
const router = readStats('cpu=7\r\nmem=5/20\nhdd=8/10\nif=120/300\nuser=joe|ssh|::1\nREACH_USERS_OK\nREACH_END', true, 0);
assert.equal(router.ram, 75);
assert.equal(router.cpu, 7);
assert.equal(router.disk, 20);
assert.equal(router.tx, 300);
assert.deepEqual(router.users, ['joe@ssh (::1)']);
assert.equal(readStats('cpu=5\nREACH_END', true, 0).disk, undefined);

mock.timers.enable({ apis: ['setTimeout'] });
const readings = [];
const publish = value => readings.push(value);
const success = JSON.stringify({ exitCode: 0, stdout: linux });
let calls = 0;
const stop = monitor({ async exec(command) {
	assert.match(command, /\/proc\/stat/);
	calls++;
	return success;
} }, false, publish);
await setImmediate();
mock.timers.tick(2999);
assert.equal(calls, 1);
mock.timers.tick(1);
await setImmediate();
assert.equal(calls, 2);
stop();
mock.timers.tick(30000);
assert.equal(calls, 2);

const reasons = [];
const slow = { async exec(_, cancelled) {
	reasons.push(await cancelled);
	throw new Error('stopped');
} };
const cancel = monitor(slow, false, publish);
cancel();
await setImmediate();
assert.deepEqual(reasons, ['cancelled']);
assert.equal(readings.length, 2);
monitor(slow, false, publish);
mock.timers.tick(8000);
await setImmediate();
assert.deepEqual(reasons, ['cancelled', 'timeout']);
assert.equal(readings.at(-1), null);
mock.timers.tick(30000);
assert.equal(readings.length, 3);
const blocked = Promise.withResolvers();
let pending = 0;
const stops = Array.from({ length: 5 }, () => monitor({ exec() {
	pending++;
	return blocked.promise;
} }, false, publish));
assert.equal(pending, 4);
for (const dispose of stops) dispose();
blocked.resolve(success);
await setImmediate();
mock.timers.tick(10000);
assert.equal(readings.length, 3);
assert.equal(pending, 4);
mock.timers.reset();
console.log('Linux and RouterOS metrics, scheduling, timeout, concurrency and cleanup passed');
