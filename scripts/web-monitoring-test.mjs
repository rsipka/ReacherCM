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
// Guest time rises by 30 ticks, already in the 50 busy user/nice ticks.
const guestStart = linux.replace('10 0 20 60 10', '10 0 20 60 10 0 0 0 0 0');
const guestEnd = linux.replace('10 0 20 60 10', '50 10 20 110 10 0 0 0 20 10');
assert.equal(readStats(guestEnd, false, 3000, readStats(guestStart, false, 0)).cpu, 50);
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
assert.equal(readStats('cpu=5\nmem=10/40\nREACH_END', true, 0).disk, undefined);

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
async function advance(ms) {
	mock.timers.tick(ms);
	await setImmediate();
}

let attempts = 0;
const recovered = monitor({ exec(command, cancelled) {
	attempts++;
	if (attempts === 2) return slow.exec(command, cancelled);
	return Promise.resolve(attempts === 1 ? success : success.replace('MemAvailable: 30', 'MemAvailable: 10'));
} }, false, publish);
await setImmediate();
assert.equal(readings.at(-1).ram, 70);
await advance(3000);
await advance(8000);
assert.deepEqual(reasons, ['cancelled', 'timeout']);
assert.equal(readings.at(-1), 'retrying');
await advance(3000);
assert.equal(readings.at(-1).ram, 90);
recovered();

const failures = [];
let requests = 0;
const transient = { async exec() {
	requests++;
	throw new Error('temporary');
} };
monitor(transient, false, value => failures.push(value));
await setImmediate();
for (const delay of [3000, 6000, 12000, 24000]) {
	const before = requests;
	await advance(delay - 1);
	assert.equal(requests, before);
	await advance(1);
	assert.equal(requests, before + 1);
}
assert.deepEqual(failures, ['retrying', 'retrying', 'retrying', 'retrying', null]);
await advance(60000);
assert.equal(requests, 5);
const stopRetry = monitor(transient, false, publish);
await setImmediate();
stopRetry();
await advance(60000);
assert.equal(requests, 6);

const unsupported = [];
monitor({ async exec() {
	return JSON.stringify({ exitCode: 0, stdout: 'REACH_SECTION\n'.repeat(4) + 'REACH_END' });
} }, false, value => unsupported.push(value));
await setImmediate();
assert.deepEqual(unsupported, [null]);

const routerCommands = [];
const routerReadings = [];
const routerHost = { async exec(command) {
	routerCommands.push(command);
	const valid = routerCommands.length === 3;
	return JSON.stringify({ exitCode: 0, stdout: valid ? 'cpu=12\nmem=10/40\nREACH_END' : 'cpu=12\nREACH_END' });
} };
monitor(routerHost, true, value => routerReadings.push(value));
await setImmediate();
for (let i = 0; i < 4; i++) await advance(3000);
assert.deepEqual(routerReadings.map(value => value?.cpu ?? value), ['retrying', 'retrying', 12, 'retrying', 'retrying']);
await advance(3000);
assert.equal(routerReadings.at(-1), null);
await advance(60000);
assert.equal(routerCommands.length, 6);
const reconnect = monitor(routerHost, true, value => routerReadings.push(value));
await setImmediate();
await advance(3000);
assert.deepEqual(routerReadings.slice(6), ['retrying', 'retrying']);
assert.equal(routerCommands.length, 8);
assert(routerCommands.every(command => command.includes('/system resource') && !command.includes('/proc')));
reconnect();
const beforeBlocked = readings.length;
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
assert.equal(readings.length, beforeBlocked);
assert.equal(pending, 4);
mock.timers.reset();
console.log('Linux and RouterOS metrics, scheduling, timeout, concurrency and cleanup passed');
