/**
 * Many tabs in the tab bar, in a browser page with a stand-in for Tauri.
 *
 * What it proves:
 *   - Tabs shrink together before anything scrolls; no arrows then.
 *   - Past their min width the strip scrolls inside the window (the bar
 *     never grows wider than it), with scroll arrows and a tab list.
 *   - The active tab is kept in view; the mouse wheel scrolls sideways;
 *     the arrows scroll and disable at the ends.
 *   - The tab list lists every tab and picking one shows it.
 *   - Dragging a tab from the scrolled bar onto the terminal still splits.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/tabs-overflow-live-test.mjs
 */

import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';
import net from 'node:net';
import path from 'node:path';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

let chromium;
try {
	({ chromium } = await import('playwright'));
} catch {
	try {
		({ chromium } = createRequire(import.meta.url)('playwright'));
	} catch {
		console.log('SKIP: playwright is not installed');
		process.exit(0);
	}
}

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(fn, ms = 15000, step = 50) {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await sleep(step);
	}
	return false;
}

const port = await new Promise((resolve) => {
	const s = net.createServer().listen(0, () => {
		const p = s.address().port;
		s.close(() => resolve(p));
	});
});
const vite = spawn('npx', ['vite', 'dev', '--port', String(port), '--strictPort'], { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'] });
let viteOut = '';
vite.stdout.on('data', (d) => (viteOut += d));
vite.stderr.on('data', (d) => (viteOut += d));
const up = await until(async () => {
	try {
		return (await fetch(`http://localhost:${port}/`)).ok;
	} catch {
		return false;
	}
}, 60000, 250);
if (!up) {
	console.log('FAIL: vite did not start\n' + viteOut);
	vite.kill();
	process.exit(1);
}



const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const ctx = await browser.newContext({ viewport: { width: 1200, height: 700 }, colorScheme: 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
const page = await ctx.newPage();
await page.addInitScript(() => {
	if (!localStorage.getItem('reach-settings')) localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme: 'dark' }));
});
const auth = { type: 'Password', password: 'x' };
const SESSIONS = [
	{ id: 's1', name: 'web-01', host: '10.0.0.10', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [], alt_addresses: [{ label: 'External', host: 'web.example.com', port: 22 }] },
	{ id: 's2', name: 'db-01', host: '10.0.0.20', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [] }
];
const CREDS = [
	{ id: 'c1', name: 'Ops', username: 'ops', auth_method: auth },
	{ id: 'c2', name: 'Backup', username: 'backup', auth_method: auth }
];
const calls = [];
page.on('pageerror', (e) => console.log(`  page error: ${e.message}`, process.env.STACK ? e.stack : ''));
await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
	calls.push({ cmd, args });
	switch (cmd) {
		case 'plugin:event|listen':
			return args.handler;
		case 'vault_has_identity':
		case 'credential_has_master_password':
		case 'vault_auto_unlock':
			return true;
		case 'vault_is_locked':
		case 'vault_is_held':
			return false;
		case 'session_list':
			return SESSIONS;
		case 'saved_credential_list':
			return CREDS;
		case 'session_list_folders':
		case 'vault_list':
		case 'vault_duplicates':
		case 'ssh_list_connections':
		case 'snippet_list':
		case 'theme_list_installed':
		case 'theme_fetch_registry':
		case 'plugin:window|available_monitors':
			return [];
		case 'share_load':
		case 'share_get_config':
			return { enabled: false, iceServers: [] };
		case 'mcp_status':
			return { enabled: false, running: false, port: null, shared: [] };
		case 'history_start':
			return { recording: 'commands', paused: false, logFile: null };
		default:
			return null;
	}
});
await page.addInitScript(() => {
	const callbacks = new Map();
	let next = 1;
	window.__TAURI_INTERNALS__ = {
		metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
		transformCallback(cb, once) {
			const id = next++;
			callbacks.set(id, (d) => {
				if (once) callbacks.delete(id);
				cb(d);
			});
			return id;
		},
		unregisterCallback(id) {
			callbacks.delete(id);
		},
		invoke: (cmd, args) => window.__bridge({ cmd, args: args ?? {} }),
		convertFileSrc: (p) => p
	};
	window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
});

async function shot(name, sel = '.tabbar') {
	if (!process.env.SHOT_DIR) return;
	await sleep(400);
	const el = sel ? page.locator(sel).first() : page;
	await el.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}
const strip = page.locator('.tabs-scroll');
const tabEls = page.locator('.tabs-scroll .tab');
const stripState = () =>
	strip.evaluate((el) => ({ left: el.scrollLeft, max: el.scrollWidth - el.clientWidth, width: el.clientWidth }));
const activeInView = () =>
	page.evaluate(() => {
		const s = document.querySelector('.tabs-scroll').getBoundingClientRect();
		const a = document.querySelector('.tabs-scroll .tab.active')?.getBoundingClientRect();
		return !!a && a.left >= s.left - 1 && a.right <= s.right + 1;
	});
const plus = page.locator('.new-tab-btn[aria-label^="New"]').last();
async function openTabs(n) {
	for (let i = 0; i < n; i++) {
		const before = await tabEls.count();
		await plus.click();
		await until(async () => (await tabEls.count()) > before, 5000);
	}
}

try {
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.tabbar', { timeout: 30000 });
	await page.waitForSelector('.new-tab-btn', { timeout: 30000 });

	await openTabs(3);
	const wide = await tabEls.first().evaluate((el) => el.offsetWidth);
	check('a few tabs at full width', wide >= 195, String(wide));
	check('no arrows with room to spare', (await page.locator('.scroll-btn').count()) === 0);

	await openTabs(5);
	const s8 = await stripState();
	const w8 = await tabEls.first().evaluate((el) => el.offsetWidth);
	check('eight tabs still fit', s8.max <= 0, JSON.stringify(s8));
	check('by shrinking together', w8 < 200 && w8 >= 100, String(w8));
	await shot('shrunk');

	await openTabs(14);
	const n = await tabEls.count();
	const s = await stripState();
	check('many tabs overflow the strip', s.max > 0, JSON.stringify(s));
	const barW = await page.locator('.tabbar').evaluate((el) => el.getBoundingClientRect().right);
	check('the bar stays inside the window', barW <= 1200 + 0.5, String(barW));
	const wMin = await tabEls.first().evaluate((el) => el.offsetWidth);
	check('tabs stop at their min width', wMin >= 99 && wMin <= 101, String(wMin));
	check('arrows and the tab list show', (await page.locator('.scroll-btn').count()) === 2 && (await page.locator('.list-btn').count()) === 1);
	check('the new (active) tab is in view', await until(activeInView, 3000));
	check('the right arrow is disabled at the end', await until(async () => await page.locator('.scroll-btn').last().isDisabled(), 3000));
	await shot('overflow');

	await strip.hover();
	await page.mouse.wheel(0, -400);
	check('the wheel scrolls the strip sideways', await until(async () => (await stripState()).left < s.max - 100, 3000), JSON.stringify(await stripState()));
	await page.mouse.wheel(0, -100000);
	check('to the start', await until(async () => (await stripState()).left === 0, 3000));
	check('left arrow disabled at the start', await page.locator('.scroll-btn').first().isDisabled());
	await page.locator('.scroll-btn').last().click();
	check('the right arrow scrolls', await until(async () => (await stripState()).left > 100, 3000));

	await page.locator('.list-btn').click();
	const items = page.locator('.menu[role="menu"] .item');
	await until(async () => (await items.count()) >= n, 3000);
	check('the list has every tab', (await items.count()) === n, `${await items.count()} vs ${n}`);
	await shot('list', null);
	await items.nth(1).click();
	check('picking one activates it', await until(async () => (await tabEls.nth(1).getAttribute('aria-selected')) === 'true', 3000));
	check('and scrolls it into view', await until(activeInView, 3000));

	// Drag the second tab out of the scrolled bar onto the terminal's right side.
	const t2 = await tabEls.nth(2).boundingBox();
	await page.mouse.move(t2.x + 30, t2.y + t2.height / 2);
	await page.mouse.down();
	await page.mouse.move(t2.x + 60, t2.y + 40, { steps: 5 });
	await page.mouse.move(1120, 400, { steps: 10 });
	await sleep(200);
	await shot('drag', null);
	await page.mouse.up();
	check('dragging a tab onto the terminal still splits', await until(async () => (await page.locator('.tabs-scroll .tab.in-split').count()) >= 2, 3000));
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.message}`);
} finally {
	await browser.close();
	vite.kill();
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
