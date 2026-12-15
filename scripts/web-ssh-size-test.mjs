import assert from 'node:assert/strict';
import { openSizedShell } from '../web/src/lib/ssh-size.ts';

for (const scenario of ['resize during startup', 'same size', 'tab closed']) {
	let listener;
	const term = { cols: 80, rows: 24, onResize(fn) { listener = fn; } };
	function fit(cols, rows) {
		Object.assign(term, { cols, rows });
		listener?.({ cols, rows });
	}

	const ready = Promise.withResolvers();
	const remote = [];
	const opening = openSizedShell(term, (cols, rows) => {
		assert.deepEqual([cols, rows], [80, 24]);
		return ready.promise;
	}, (cols, rows) => remote.push([cols, rows]), () => scenario === 'tab closed');

	if (scenario !== 'same size') {
		fit(105, 42);
		fit(110, 38);
	}
	assert.deepEqual(remote, []);
	ready.resolve();
	await opening;
	assert.deepEqual(remote, scenario === 'resize during startup' ? [[110, 38]] : []);

	remote.length = 0;
	fit(120, 50);
	assert.deepEqual(remote, scenario === 'tab closed' ? [] : [[120, 50]]);
}
console.log('web SSH shell sizing: ok');
