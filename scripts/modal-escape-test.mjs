import assert from 'node:assert/strict';
import { registerModal } from '../src/lib/components/shared/modal-escape.ts';

globalThis.document = new EventTarget();
globalThis.Node = { DOCUMENT_POSITION_FOLLOWING: 4 };
function dialog(order, parentElement = null) {
	return {
		order, parentElement, isConnected: true,
		compareDocumentPosition: other => order < other.order ? 4 : 2
	};
}
function escape(options = {}) {
	const event = Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape', ...options });
	document.dispatchEvent(event);
	return event.defaultPrevented;
}

const calls = [];
const settings = dialog(1);
const deploy = dialog(2, { parentElement: settings });
let running = true;
const closeSettings = registerModal(settings, 100, () => calls.push('settings'));
const closeDeploy = registerModal(deploy, 100, () => {
	calls.push(running ? 'busy' : 'results');
	if (!running) closeDeploy();
});
assert.equal(escape(), true);
assert.deepEqual(calls, ['busy'], 'Escape during deployment must leave Settings mounted');
const closeAuth = registerModal(dialog(0), 1000, () => calls.push('auth'));
escape();
assert.deepEqual(calls, ['busy', 'auth'], 'authentication above Settings takes priority');
closeAuth();
running = false;
escape();
escape({ repeat: true });
assert.deepEqual(calls, ['busy', 'auth', 'results'], 'closing results cannot dismiss Settings');
escape();
assert.equal(calls.at(-1), 'settings');
closeSettings();
assert.equal(escape(), false, 'listener removed after last close');

// Equal z-index siblings paint in document order, independent of registration.
const last = registerModal(dialog(4), 100, () => calls.push('last'));
const first = registerModal(dialog(3), 100, () => calls.push('first'));
escape();
assert.equal(calls.at(-1), 'last');
last();
first();
console.log('Modal Escape routing passed');
