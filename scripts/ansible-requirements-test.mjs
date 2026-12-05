// Tests for requirements.yml edits. Run: npm run ansible-requirements:test
import { strict as assert } from 'node:assert';
import { parse } from 'yaml';
import { addRequirement, hasRequirement } from '../src/lib/ansible/requirements.ts';

let passed = 0;
function test(name, fn) {
	try {
		fn();
		passed++;
	} catch (e) {
		console.error(`✗ ${name}\n  ${e.message}`);
		process.exitCode = 1;
	}
}

test('an empty file gets the list', () => {
	const out = addRequirement('', 'roles', 'geerlingguy.docker');
	assert.deepEqual(parse(out), { roles: [{ name: 'geerlingguy.docker' }] });
	assert.ok(out.startsWith('---'));
});

test('comments and other entries stay', () => {
	const text = '---\n# what this project needs\ncollections:\n  - community.general  # always\nroles:\n  - src: foo.bar\n';
	const out = addRequirement(text, 'collections', 'community.docker');
	assert.ok(out.includes('# what this project needs'));
	assert.ok(out.includes('# always'));
	assert.deepEqual(parse(out).collections, ['community.general', { name: 'community.docker' }]);
	assert.deepEqual(parse(out).roles, [{ src: 'foo.bar' }]);
});

test('already listed means unchanged', () => {
	const text = 'collections:\n  - name: Community.Docker\n    version: ">=3"\n';
	assert.equal(addRequirement(text, 'collections', 'community.docker'), text);
	assert.equal(hasRequirement(text, 'collections', 'community.docker'), true);
	assert.equal(hasRequirement('roles:\n  - src: foo.bar\n', 'roles', 'foo.bar'), true);
});

test('a file that is not a mapping is refused', () => {
	assert.throws(() => addRequirement('- a\n- b\n', 'roles', 'x'));
	assert.throws(() => addRequirement('roles: nope\n', 'roles', 'x'));
});

console.log(`${passed} passed${process.exitCode ? ', with failures' : ''}`);
