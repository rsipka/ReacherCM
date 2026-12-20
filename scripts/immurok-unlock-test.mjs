// Exercise the lock screen's IPC boundary without a physical device.
import assert from 'node:assert/strict';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import { immurokUnlock } from '../src/lib/ipc/vault.ts';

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
