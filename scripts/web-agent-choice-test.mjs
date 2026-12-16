import assert from 'node:assert/strict';
import { automaticAgent } from '../web/src/lib/agent-choice.ts';

const initial = (plan, agents) => automaticAgent(plan, agents, 'initial');
const first = { id: 'a', online: true };
const second = { id: 'b', online: true };
const offline = { ...second, online: false };
const plain = { agent: null };
const saved = { agent: { id: second.id, name: 'Saved' } };

assert.equal(initial(plain, [first]), first);
for (const agents of [[], [offline], [first, second], [first, offline]]) {
	assert.equal(initial(plain, agents), undefined);
}
assert.equal(initial(saved, [first, second]), second);
assert.equal(initial(saved, [first]), undefined);
assert.equal(initial(saved, [first, offline]), undefined);
assert.equal(initial({ ...plain, wireguardSkipped: true }, [first]), undefined);
// A failed, then B became the only registration. Retry is discovery only.
assert.equal(automaticAgent(plain, [second], 'refresh'), undefined);
assert.equal(automaticAgent(saved, [second], 'refresh'), undefined);
console.log('Web Link agent selection passed');
