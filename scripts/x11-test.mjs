/**
 * Tests the X11 helpers of the terminal bar, X11 dialog and Run X
 * application dialog.
 *
 * Run: node --experimental-strip-types scripts/x11-test.mjs
 */

import { asksForX11, endReason, remember, x11Tone, minutesLeft, needsXauth, RECENT_MAX } from '../src/lib/terminal/x11.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name} ${extra}`);
	}
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

check('tone', x11Tone('on') === 'ok' && x11Tone('waiting') === 'wait' && x11Tone('refused') === 'warn');
check('minutes round up', minutesLeft(61) === 2 && minutesLeft(0) === 0);
check('xauth reason', needsXauth('untrusted X11 forwarding setup failed: xauth key data not generated') && !needsXauth(null));

let r = remember(['a', 'b'], ' b ');
check('recent: newest first, no repeat', eq(r, ['b', 'a']), JSON.stringify(r));
r = [];
for (let i = 0; i < 15; i++) r = remember(r, `cmd${i}`);
check('recent: capped', r.length === RECENT_MAX && r[0] === 'cmd14');
check('recent: blank ignored', eq(remember(['a'], '  '), ['a']));

const app = (o) => ({ running: false, exitCode: 0, output: '', ...o });
check('end: running', endReason(app({ running: true })) === null);
check('end: fine', endReason(app({})) === null);
check('end: not found', endReason(app({ exitCode: 127, output: 'sh: 1: xclok: not found' })) === 'not_found');
check('end: no display', endReason(app({ exitCode: 1, output: 'Error: Can\'t open display: localhost:10.0' })) === 'no_display');
check('end: failed', endReason(app({ exitCode: 2, output: 'boom' })) === 'failed');
check('end: exit 0 mentioning not found', endReason(app({ output: 'config file not found' })) === null);

check('asks: yes', asksForX11(['Compression yes', 'ForwardX11 yes'], false));
check('asks: = form', asksForX11(['forwardx11=yes'], false));
check('asks: no', !asksForX11(['ForwardX11 no'], false) && !asksForX11(undefined, false));
check('asks: ForwardX11Trusted alone is not it', !asksForX11(['ForwardX11Trusted yes'], false));
check('asks: X11 desktop', asksForX11([], true));

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
