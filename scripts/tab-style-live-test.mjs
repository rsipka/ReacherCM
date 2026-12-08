/**
 * Settings > Appearance > Tab style, in a browser page with a stand-in for
 * Tauri.
 *
 * What it proves:
 *   - Classic stays square with the accent line on top.
 *   - Rounded gives the tabs rounded top corners; the open one still joins
 *     the page below.
 *   - Pills are rounded chips inside the bar's height.
 *   - The setting is picked in Settings and survives a reload.
 *   - Many tabs still shrink, then scroll, in every style.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots (THEME=light for the light theme).
 *
 * Run: node scripts/tab-style-live-test.mjs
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
const ctx = await browser.newContext({ viewport: { width: 1200, height: 700 }, colorScheme: process.env.THEME === 'light' ? 'light' : 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
const page = await ctx.newPage();
await page.addInitScript((theme) => {
	if (!localStorage.getItem('reach-settings')) localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme }));
}, process.env.THEME === 'light' ? 'light' : 'dark');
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

const setStyle = (v) =>
	page.evaluate((v) => {
		const s = JSON.parse(localStorage.getItem('reach-settings'));
		s.tabStyle = v;
		localStorage.setItem('reach-settings', JSON.stringify(s));
	}, v);
const tabCss = (sel) =>
	page.locator(sel).first().evaluate((el) => {
		const c = getComputedStyle(el);
		const bar = document.querySelector('.tabbar').getBoundingClientRect();
		const r = el.getBoundingClientRect();
		return { radius: parseFloat(c.borderTopLeftRadius), bottomRadius: parseFloat(c.borderBottomLeftRadius), height: r.height, top: r.top - bar.top, bottom: bar.bottom - r.bottom, shadow: c.boxShadow };
	});

try {
	for (const style of ['classic', 'rounded', 'pill']) {
		await page.goto(`http://localhost:${port}/`);
		await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
		await setStyle(style);
		await page.reload();
		await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
		await openTabs(4);
		await tabEls.nth(1).click();
		await until(async () => (await tabEls.nth(1).getAttribute('aria-selected')) === 'true', 3000);
		await page.mouse.move(600, 500);
		const a = await tabCss('.tabs-scroll .tab.active');
		const r = await tabCss('.tabs-scroll .tab:not(.active)');
		console.log(`  ${style}: ${JSON.stringify(a)}`);
		if (style === 'classic') {
			check('classic: square', a.radius === 0 && r.radius === 0);
			check('classic: accent line on top', /inset/.test(a.shadow));
		} else if (style === 'rounded') {
			check('rounded: top corners rounded, bottom square', a.radius >= 6 && a.bottomRadius === 0);
			check('rounded: open tab reaches the bar bottom', a.bottom <= 0.5, String(a.bottom));
			check('rounded: room above the tabs', a.top >= 4, String(a.top));
		} else {
			check('pill: fully rounded', a.radius >= a.height / 2 - 1 && a.bottomRadius >= a.height / 2 - 1);
			check('pill: inside the bar', a.top >= 3 && a.bottom >= 3, JSON.stringify(a));
		}
		await shot(`${style}${process.env.THEME === 'light' ? '-light' : ''}`, null);
		await openTabs(14);
		const s = await stripState();
		const w = await tabEls.first().evaluate((el) => el.offsetWidth);
		check(`${style}: many tabs shrink, then scroll`, s.max > 0 && w >= 99 && w <= 101, JSON.stringify({ ...s, w }));
	}

	// Pick it in Settings and keep it.
	await page.evaluate(() => {
		const s = JSON.parse(localStorage.getItem('reach-settings'));
		localStorage.setItem('reach-settings', JSON.stringify({ ...s, tabStyle: 'classic' }));
	});
	await page.reload();
	await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
	await page.keyboard.press('Control+,');
	const sel = page.locator('select[aria-label="Tab style"]');
	if (!(await sel.count())) {
		await page.locator('text=Appearance').first().click().catch(() => {});
	}
	await sel.waitFor({ timeout: 5000 });
	await sel.selectOption('rounded');
	check('Settings switches the bar', await until(async () => (await page.locator('.tabbar.tabs-rounded').count()) === 1, 3000));
	await shot(`settings${process.env.THEME === 'light' ? '-light' : ''}`, null);
	await page.reload();
	await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
	check('and keeps it after a reload', (await page.locator('.tabbar.tabs-rounded').count()) === 1);
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.message}`);
} finally {
	await browser.close();
	vite.kill();
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
