import assert from 'node:assert/strict';
import { automaticAgent } from '../web/src/lib/agent-choice.ts';

const first = { id: 'a', online: true };
const second = { id: 'b', online: true };
const offline = { ...second, online: false };
const plain = { agent: null };
const saved = { agent: { id: second.id, name: 'Saved' } };

assert.equal(automaticAgent(plain, [first]), first);
for (const agents of [[], [offline], [first, second], [first, offline]]) {
	assert.equal(automaticAgent(plain, agents), undefined);
}
assert.equal(automaticAgent(saved, [first, second]), second);
assert.equal(automaticAgent(saved, [first]), undefined);
assert.equal(automaticAgent(saved, [first, offline]), undefined);
assert.equal(automaticAgent({ ...plain, wireguardSkipped: true }, [first]), undefined);
console.log('Web Link agent selection passed');
