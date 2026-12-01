import assert from 'node:assert/strict';
import test from 'node:test';
import { canMaskSelection, literalMaskPattern, suggestMaskPattern } from '../src/lib/terminal/mask-pattern.ts';

const sample = (selected, before = '', after = '') => ({ selected, before, after });

test('suggests a field or ID rule without copying the selected value', () => {
	assert.equal(suggestMaskPattern(sample('CORP-123456')), String.raw`\bCORP-[0-9]{6}\b`);
	assert.equal(
		suggestMaskPattern(sample('example value', 'custom.field: "', '"')),
		String.raw`^[ \t]*(?:export[ \t]+)?custom\.field[ \t]*:[ \t]+.+`
	);
	assert.equal(
		suggestMaskPattern(sample('export EXAMPLE_FIELD=value')),
		String.raw`^[ \t]*(?:export[ \t]+)?EXAMPLE_FIELD[ \t]*=[ \t]*.+`
	);
});

test('leaves ambiguous strings for manual or exact matching', () => {
	assert.equal(suggestMaskPattern(sample('example=value')), '');
	assert.equal(suggestMaskPattern(sample('YWFhYmJi==')), '');
	assert.equal(suggestMaskPattern(sample('example', 'example.field: ', ' remaining value')), '');
	assert.equal(canMaskSelection('a\nb'), false);
	assert.equal(canMaskSelection('   '), false);
	assert.equal(canMaskSelection('Hi.42'), true);
});

test('exact matching escapes regex metacharacters and preserves edge whitespace', () => {
	const text = ' [ab]+\\path.$ ';
	const regex = new RegExp(literalMaskPattern(text));
	assert.equal(regex.exec(text)?.[0], text);
	assert.equal(regex.test(text.trim()), false);
});
