// Exercise the lock screen's IPC boundary without a physical device.
import assert from 'node:assert/strict';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import { immurokUnlock, immurokPrepare, immurokCancelSetup, immurokEnable } from '../src/lib/ipc/vault.ts';

globalThis.window = { crypto: globalThis.crypto };
const attempts = [];
const decisions = [];
mockIPC((command, args) => {
	if (command === 'vault_immurok_decide') {
		decisions.push(args);
		return;
	}
	assert.equal(command, 'vault_immurok_unlock');
	return new Promise((resolve) => attempts.push({ progress: args.progress, resolve }));
});

let commits = 0;
const commit = () => commits++;
for (const early of [false, true]) {
	const controller = new AbortController();
	const result = immurokUnlock(controller.signal, commit);
	const { progress, resolve } = attempts.at(-1);
	const id = early ? 'early' : 'silent';
	if (early) controller.abort();
	progress.onmessage([id, false]);
	if (!early) controller.abort();
	assert.deepEqual(decisions.at(-1), { id, accept: false });
	// Even a reply already in transit cannot commit after switching to password.
	progress.onmessage([id, true]);
	resolve(true);
	assert.equal(await result, false);
	assert.equal(commits, 0);
	assert.ok(decisions.every((d) => !d.accept));
}

const retry = immurokUnlock(new AbortController().signal, commit);
const { progress, resolve } = attempts.at(-1);
progress.onmessage(['retry', false]);
progress.onmessage(['retry', true]);
assert.deepEqual(decisions.at(-1), { id: 'retry', accept: true });
resolve(true);
assert.equal(await retry, true);
assert.equal(commits, 1);
clearMocks();

// Only the label is returned to the backend for verification or cancellation.
const calls = [];
mockIPC((command, args) => {
	calls.push([command, args]);
	if (command === 'vault_immurok_prepare') return ['RCM-Vault-example', 'private'];
});
const [label] = await immurokPrepare();
await immurokEnable(label);
await immurokCancelSetup(label);
await immurokEnable();
assert.deepEqual(calls.slice(1), [
	['vault_immurok_enable', { label }],
	['vault_immurok_cancel_setup', { label }],
	['vault_immurok_enable', { label: null }]
]);
clearMocks();

// Never suggest deleting an enrolled key on a late or unconfirmed cancellation.
for (const outcome of [false, undefined, 'error', true]) {
	let finish;
	let cleanup = 0;
	mockIPC((cmd, args) => {
		assert.equal(cmd, 'vault_immurok_cancel_setup');
		assert.deepEqual(args, { label });
		return new Promise((resolve, reject) => {
			finish = () => outcome === 'error' ? reject(new Error('offline')) : resolve(outcome);
		});
	});
	const pending = immurokCancelSetup(label, () => cleanup++);
	assert.equal(cleanup, 0);
	finish();
	await pending;
	assert.equal(cleanup, outcome === true ? 1 : 0);
	clearMocks();
}
