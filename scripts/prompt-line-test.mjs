/**
 * Tests reading the command typed at a shell prompt (#lib/terminal/prompt-line):
 * where it starts, lines that wrap, the cursor inside it, output in between,
 * and the keys that erase it for the command picker.
 *
 * Run: node --import ./scripts/resolve-lib.mjs scripts/prompt-line-test.mjs
 */

import { readTyped, eraseKeys, isTerminalReport, PromptTracker } from '#lib/terminal/prompt-line.js';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const section = (s) => console.log(`\n${s}`);
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** A screen of `cols` columns from rows of text; `wrapped` marks rows that
 *  continue the one above. */
function screen(rows, cursorRow, cursorX, { cols = 20, wrapped = [], type = 'normal' } = {}) {
	return {
		type,
		cursorRow,
		cursorX,
		getLine(r) {
			if (r < 0 || r >= rows.length) return undefined;
			const text = rows[r].padEnd(cols, ' ');
			return {
				isWrapped: wrapped.includes(r),
				translateToString(trim = false, start = 0, end = cols) {
					const s = text.slice(start, end);
					return trim ? s.trimEnd() : s;
				}
			};
		}
	};
}

section('reading the typed line');
check('after the prompt', same(readTyped(screen(['$ git sta'], 0, 9), 0, 2), { before: 'git sta', after: '' }));
check('cursor inside', same(readTyped(screen(['$ git status'], 0, 5), 0, 2), { before: 'git', after: ' status' }));
check('typed space kept', same(readTyped(screen(['$ git '], 0, 6), 0, 2), { before: 'git ', after: '' }));
check('nothing typed', same(readTyped(screen(['$ '], 0, 2), 0, 2), { before: '', after: '' }));
check(
	'wrapped onto the next row',
	same(readTyped(screen(['$ echo abcdefghijklm', 'nopq'], 1, 4, { wrapped: [1] }), 0, 2), { before: 'echo abcdefghijklmnopq', after: '' })
);
check(
	'cursor on the first of two wrapped rows',
	same(readTyped(screen(['$ echo abcdefghijklm', 'nopq'], 0, 7, { wrapped: [1] }), 0, 2), { before: 'echo ', after: 'abcdefghijklmnopq' })
);
check('output in between', readTyped(screen(['$ ls', 'a.txt', '$ '], 2, 2), 0, 2) === null);
check('cursor left of the start', readTyped(screen(['$ x'], 0, 1), 0, 2) === null);
check('full-screen program', readTyped(screen(['~'], 0, 0, { type: 'alternate' }), 0, 0) === null);
check('start scrolled away', readTyped(screen(['$ x'], 0, 3), -1, 0) === null);

section('erasing it');
check('end of line', eraseKeys({ before: 'git', after: '' }, false) === '\x7f\x7f\x7f');
check('cursor inside', eraseKeys({ before: 'ab', after: 'c' }, false) === '\x1b[C\x7f\x7f\x7f');
check('application cursor keys', eraseKeys({ before: '', after: 'x' }, true) === '\x1bOC\x7f');
check('characters, not bytes', eraseKeys({ before: 'čš', after: '' }, false) === '\x7f\x7f');
check('nothing typed', eraseKeys({ before: '', after: '' }, false) === '');

section('terminal reports are not keys');
check('focus in', isTerminalReport('\x1b[I'));
check('cursor position', isTerminalReport('\x1b[12;4R'));
check('device attributes', isTerminalReport('\x1b[?1;2c'));
check('arrow up is a key', !isTerminalReport('\x1b[A'));
check('letter is a key', !isTerminalReport('a'));

section('following the prompt');
{
	let rows = ['$ '];
	let cursor = { row: 0, x: 2 };
	const marks = [];
	const t = new PromptTracker(
		() => screen(rows, cursor.row, cursor.x),
		() => {
			const m = { line: cursor.row, isDisposed: false, dispose() { this.isDisposed = true; } };
			marks.push(m);
			return m;
		}
	);
	check('fresh prompt reads nothing', t.typed() === null);
	t.key('g');
	rows = ['$ gi'];
	cursor = { row: 0, x: 4 };
	t.key('i');
	check('first key marks the start', same(t.typed(), { before: 'gi', after: '' }));
	check('one mark for the line', marks.length === 1);
	t.key('\x1b[A');
	rows = ['$ git log'];
	cursor = { row: 0, x: 9 };
	check('history recall read from screen', same(t.typed(), { before: 'git log', after: '' }));
	t.key('\r');
	rows = ['$ git log', 'commit 1', '$ '];
	cursor = { row: 2, x: 2 };
	check('after Enter nothing', t.typed() === null);
	t.key('l');
	rows = ['$ git log', 'commit 1', '$ l'];
	cursor = { row: 2, x: 3 };
	check('next line starts anew', same(t.typed(), { before: 'l', after: '' }) && marks[0].isDisposed);
	t.key('\x03');
	rows = ['$ git log', 'commit 1', '$ l^C', '$ '];
	cursor = { row: 3, x: 2 };
	t.promptEnd();
	check('OSC 133;B marks before a key', same(t.typed(), { before: '', after: '' }));
	check('start cell', same(t.startCell(), { row: 3, col: 2 }));
	t.dispose();
	check('disposed', t.typed() === null);
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
