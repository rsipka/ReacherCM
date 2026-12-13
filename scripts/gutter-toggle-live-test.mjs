/**
 * Hiding the line numbers and times column (#lib/state/terminal-gutter), in a
 * browser page with a stand-in for Tauri: once as a desktop, once as a phone.
 *
 * What it proves:
 *   - A desktop shows the column when Settings turn it on; the terminal bar
 *     button and the right-click menu hide and show it in that tab.
 *   - A phone hides it by default even with line numbers on, and its bar or
 *     menu shows it in that tab; "Show on phones and tablets" shows it.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/gutter-toggle-live-test.mjs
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
const vite = spawn('npx', ['vite', 'dev', '--port', String(port), '--strictPort'], { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'], detached: true });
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



const require = createRequire(import.meta.url);
const { devices } = require('playwright');
const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const auth = { type: 'Password', password: 'x' };
const SESSIONS = [{ id: 's1', name: 'web-01', host: '10.0.0.10', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [] }];

async function open(phone, extra) {
	const ctx = await browser.newContext(phone
		? { ...devices['Pixel 7'], colorScheme: 'dark', ...(process.env.SHOT_DIR ? {} : { deviceScaleFactor: 1 }) }
		: { viewport: { width: 1200, height: 700 }, colorScheme: 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
	const page = await ctx.newPage();
	await page.addInitScript((extra) => {
		localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, serverMonitoring: false, terminalBar: 'always', mobileBarShow: 'never', terminalLineNumbers: true, terminalTimestamps: true, ...extra }));
	}, extra);
	const calls = [];
	page.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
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
			case 'ssh_connect':
				return args.params?.id ?? args.id ?? null;
			case 'session_list_folders':
			case 'saved_credential_list':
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
				return { recording: false, level: null, logPath: null };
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
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.session-card', { timeout: 30000 });
	const card = page.locator('.session-card', { hasText: 'web-01' }).locator('.card-main');
	if (phone) await card.tap();
	else await card.dblclick();
	if (!(await until(() => calls.some((c) => c.cmd === 'ssh_connect'), 8000))) throw new Error('no ssh_connect');
	await page.waitForSelector('.term-bar', { timeout: 10000 });
	await page.evaluate(() => document.querySelector('.toast-container')?.remove());
	return { ctx, page };
}

const gutterCount = (page) => page.locator('.terminal-wrapper .terminal-gutter').count();
const button = (page) => page.locator('.term-bar button[aria-label$="line numbers and times"]');
async function shot(page, name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(400);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}

try {
	console.log('desktop');
	let { ctx, page } = await open(false, {});
	check('the column shows', await until(async () => (await gutterCount(page)) === 1, 5000));
	await shot(page, 'desktop-shown');
	check('the bar has a pressed toggle', (await button(page).getAttribute('aria-pressed')) === 'true');
	await button(page).click();
	check('the bar button hides it', await until(async () => (await gutterCount(page)) === 0, 3000));
	await shot(page, 'desktop-hidden');
	await page.locator('.terminal-container').first().click({ button: 'right' });
	const item = page.getByText('Show line numbers and times', { exact: true });
	check('the right-click menu offers to show it', await until(async () => (await item.count()) > 0, 3000));
	await shot(page, 'desktop-menu');
	await item.first().click();
	check('and shows it again', await until(async () => (await gutterCount(page)) === 1, 3000));
	await ctx.close();

	console.log('\nphone');
	({ ctx, page } = await open(true, {}));
	await sleep(800);
	check('hidden by default on a phone', (await gutterCount(page)) === 0);
	await shot(page, 'phone-hidden');
	check('the bar offers to show it', (await button(page).getAttribute('aria-pressed')) === 'false');
	await button(page).tap();
	check('the bar button shows it in this tab', await until(async () => (await gutterCount(page)) === 1, 3000));
	await shot(page, 'phone-shown');
	await button(page).tap();
	check('and hides it again', await until(async () => (await gutterCount(page)) === 0, 3000));
	await ctx.close();

	({ ctx, page } = await open(true, { terminalGutterPhones: true }));
	check('Show on phones and tablets shows it', await until(async () => (await gutterCount(page)) === 1, 5000));
	await ctx.close();

	({ ctx, page } = await open(true, { terminalLineNumbers: false, terminalTimestamps: false }));
	await sleep(500);
	check('no toggle when line numbers and times are off', (await button(page).count()) === 0);
	await ctx.close();
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.stack ?? e}`);
} finally {
	await browser.close();
	try { process.kill(-vite.pid); } catch { vite.kill(); }
}
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
