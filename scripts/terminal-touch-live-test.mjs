/**
 * A finger on the terminal (src/lib/terminal/touch.ts), with the real
 * xterm.js in Chromium and real touch events (Pixel 7 sized, via CDP).
 *
 * What it proves:
 *   - A one-finger drag scrolls the scrollback, and a flick keeps going.
 *   - In a full-screen program it sends arrow keys; with mouse tracking on,
 *     wheel reports.
 *   - A hold selects the word under the finger, a drag stretches it, and
 *     lifting opens the menu; a tap does neither.
 *   - The webview's own long-press contextmenu does not get through.
 *
 * Needs Playwright's Chromium; skips cleanly without it.
 *
 * Run: node scripts/terminal-touch-live-test.mjs
 */

import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const require = createRequire(import.meta.url);

let chromium;
try {
	({ chromium } = require('playwright'));
} catch {
	console.log('SKIP: playwright is not installed');
	process.exit(0);
}
const esbuild = require('esbuild');

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'touch-test-'));
const entry = path.join(dir, 'entry.ts');
fs.writeFileSync(
	entry,
	`import { Terminal } from '@xterm/xterm';
import { attachTouch } from ${JSON.stringify(path.join(ROOT, 'src/lib/terminal/touch.ts'))};
const term = new Terminal({ cols: 40, rows: 20, scrollback: 1000, fontSize: 14 });
const host = document.getElementById('host');
term.open(host);
const w = window;
w.term = term;
w.data = [];
w.menus = [];
w.contextmenus = 0;
term.onData((d) => w.data.push(d));
host.addEventListener('contextmenu', () => w.contextmenus++);
attachTouch(term, host, { onMenu: (x, y) => w.menus.push([x, y]) });
`
);
const bundle = await esbuild.build({ entryPoints: [entry], bundle: true, write: false, format: 'iife', nodePaths: [path.join(ROOT, 'node_modules')] });
const css = fs.readFileSync(path.join(ROOT, 'node_modules/@xterm/xterm/css/xterm.css'), 'utf8');
const html = `<!doctype html><html><head><meta name="viewport" content="width=device-width"><style>${css}
body{margin:0} #host{width:400px;height:420px;touch-action:none}</style></head>
<body><div id="host"></div><script>${bundle.outputFiles[0].text}</script></body></html>`;

const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: 412, height: 800 }, hasTouch: true, isMobile: true });
const page = await ctx.newPage();
await page.setContent(html);
await page.waitForFunction(() => window.term?.element);
const cdp = await ctx.newCDPSession(page);

const box = await page.locator('.xterm-screen').boundingBox();
const cellW = box.width / 40;
const cellH = box.height / 20;
const at = (col, row) => ({ x: box.x + (col + 0.5) * cellW, y: box.y + (row + 0.5) * cellH });

async function touch(type, p) {
	await cdp.send('Input.dispatchTouchEvent', { type, touchPoints: p ? [{ x: p.x, y: p.y }] : [] });
}
/** A drag from a to b in `steps` moves over `ms`, a rest, then the lift. */
async function drag(a, b, steps, ms, rest = 0) {
	await touch('touchStart', a);
	for (let i = 1; i <= steps; i++) {
		await touch('touchMove', { x: a.x + ((b.x - a.x) * i) / steps, y: a.y + ((b.y - a.y) * i) / steps });
		await sleep(ms / steps);
	}
	if (rest) await sleep(rest);
	await touch('touchEnd');
}
const viewportY = () => page.evaluate(() => window.term.buffer.active.viewportY);
const write = (s) => page.evaluate((s) => new Promise((r) => window.term.write(s, r)), s);

// 200 numbered lines: the view is at the bottom.
await write(Array.from({ length: 200 }, (_, i) => `line ${i} alpha beta`).join('\r\n'));
const bottom = await viewportY();
check('starts at the bottom', bottom > 150, `viewportY ${bottom}`);

console.log('Scrolling');
await drag(at(10, 2), at(10, 12), 10, 400, 200);
await sleep(100);
const afterSlow = await viewportY();
check('a slow drag down scrolls back about as many rows', bottom - afterSlow >= 8 && bottom - afterSlow <= 11, `moved ${bottom - afterSlow}`);
await sleep(600);
check('a finger that stops before lifting does not glide on', (await viewportY()) === afterSlow);

await drag(at(10, 4), at(10, 14), 4, 40);
await sleep(30);
const justAfter = await viewportY();
await sleep(1500);
const settled = await viewportY();
check('a flick keeps scrolling after the lift', settled < justAfter - 3, `${justAfter} -> ${settled}`);

await drag(at(10, 14), at(10, 4), 10, 400);
await sleep(100);
check('a drag up scrolls forward', (await viewportY()) > settled);

console.log('Tap and hold');
await page.evaluate(() => {
	window.term.scrollToBottom();
	window.term.clearSelection();
});
await write('\x1b[2J\x1b[H');
await write('hello wonderful world\r\nsecond line here');
const sel = () => page.evaluate(() => window.term.getSelection());
const menus = () => page.evaluate(() => window.menus.length);
const vY = await viewportY();
const row0 = 0;
// A tap: no selection, no menu.
await touch('touchStart', at(8, row0));
await sleep(80);
await touch('touchEnd');
await sleep(100);
check('a tap selects nothing', (await sel()) === '');
check('a tap opens no menu', (await menus()) === 0);

// A hold on "wonderful".
await touch('touchStart', at(8, row0));
await sleep(600);
check('a hold selects the word', (await sel()) === 'wonderful', JSON.stringify(await sel()));
check('the menu waits for the lift', (await menus()) === 0);
// Drag on to "line" on the next row.
await touch('touchMove', at(9, row0 + 1));
await sleep(50);
await touch('touchMove', at(10, row0 + 1));
await sleep(50);
check('a drag stretches the selection', /^wonderful world\s*\nsecond l/.test(await sel()), JSON.stringify(await sel()));
await touch('touchEnd');
await sleep(100);
check('lifting opens the menu', (await menus()) === 1);
check('the selection stays for Copy', (await sel()).startsWith('wonderful'));
check('the webview long-press contextmenu is held back', (await page.evaluate(() => window.contextmenus)) === 0);
check('scrolling did not move during selection', (await viewportY()) === vY);

console.log('Full-screen programs');
await page.evaluate(() => {
	window.term.clearSelection();
	window.data = [];
});
await write('\x1b[?1049h');
await drag(at(10, 2), at(10, 2 + 5), 10, 300);
await sleep(100);
let data = await page.evaluate(() => window.data.join(''));
check('the alternate screen gets up arrows for a drag down', /^(\x1b\[A){4,6}$/.test(data), JSON.stringify(data));

await page.evaluate(() => (window.data = []));
await write('\x1b[?1000h\x1b[?1006h');
await drag(at(10, 10), at(10, 5), 10, 300);
await sleep(100);
data = await page.evaluate(() => window.data.join(''));
check('mouse tracking gets wheel-down reports for a drag up', /\x1b\[<65;\d+;\d+M/.test(data) && !/\x1b\[<64;/.test(data), JSON.stringify(data));

await browser.close();
fs.rmSync(dir, { recursive: true, force: true });
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
