/**
 * Tab colours in a browser page with a stand-in for Tauri.
 *
 * What it proves:
 *   - A session takes its own tab colour, else the nearest folder that
 *     gives one (tab colour, or folder icon colour as Settings allows).
 *   - "Only tab colours set" ignores folder icon colours; Off shows none.
 *   - The folder menu's Tab colour page sets one, and the tabs follow.
 *   - The bar draws it in every tab style.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots (THEME=light for the light theme).
 *
 * Run: node scripts/tab-colors-live-test.mjs
 */

import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startVite, stopVite } from './ci/vite.mjs';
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
const vite = startVite(ROOT, port);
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
	await stopVite(vite);
	process.exit(1);
}



const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const ctx = await browser.newContext({ viewport: { width: 1200, height: 700 }, colorScheme: process.env.THEME === 'light' ? 'light' : 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
const page = await ctx.newPage();
await page.addInitScript((theme) => {
	if (!localStorage.getItem('reach-settings')) localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme }));
}, process.env.THEME === 'light' ? 'light' : 'dark');

const auth = { type: 'Password', password: 'x' };
// Production (tab colour red) > Web (icon blue) ; Lab (no colour, icon green)
const FOLDERS = [
	{ id: 'f-prod', name: 'Production', parent_id: null, vault_id: null, tab_color: 'red', icon: 'fa:rocket' },
	{ id: 'f-web', name: 'Web', parent_id: 'f-prod', vault_id: null, icon: 'fa:globe', color: 'blue' },
	{ id: 'f-lab', name: 'Lab', parent_id: null, vault_id: null, icon: 'fa:flask', color: 'green' }
];
const SESSIONS = [
	{ id: 's1', name: 'db-01', host: '10.0.0.20', port: 22, username: 'admin', auth_method: auth, folder_id: 'f-prod', tags: [] },
	{ id: 's2', name: 'web-01', host: '10.0.0.10', port: 22, username: 'admin', auth_method: auth, folder_id: 'f-web', tags: [] },
	{ id: 's3', name: 'test-01', host: '10.0.0.30', port: 22, username: 'admin', auth_method: auth, folder_id: 'f-lab', tags: [] },
	{ id: 's4', name: 'router', host: '10.0.0.1', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [], tab_color: 'purple' },
	{ id: 's5', name: 'nas', host: '10.0.0.5', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [] }
];
const CREDS = [];
const calls = [];
page.on('pageerror', (e) => console.log(`  page error: ${process.env.CI ? e.stack : e.message}`, process.env.STACK || process.env.CI ? e.stack : ''));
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
			return FOLDERS;
		case 'session_set_folder_tab_color': {
			const f = FOLDERS.find((x) => x.id === args.folderId);
			f.tab_color = args.tabColor ?? null;
			return f;
		}
		case 'wireguard_list':
		case 'wireguard_running':
		case 'float_window_list':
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
const suffix = process.env.THEME === 'light' ? '-light' : '';
const setPref = (k, v) =>
	page.evaluate(([k, v]) => {
		const s = JSON.parse(localStorage.getItem('reach-settings'));
		s[k] = v;
		localStorage.setItem('reach-settings', JSON.stringify(s));
	}, [k, v]);
const tabColor = (name) =>
	page.evaluate((name) => {
		const tab = [...document.querySelectorAll('.tabs-scroll .tab')].find((t) => t.textContent?.includes(name));
		return tab ? (tab.classList.contains('colored') ? getComputedStyle(tab).getPropertyValue('--tab-color').trim() : '') : null;
	}, name);
async function openAll() {
	// Folders open, then each session by double click.
	for (const f of ['Production', 'Web', 'Lab']) {
		const row = page.locator('.folder-header', { hasText: f }).first().locator('.folder-toggle');
		if ((await row.getAttribute('aria-expanded').catch(() => null)) === 'false') await row.click().catch(() => {});
	}
	for (const s of SESSIONS) {
		await page.locator('.card-main', { hasText: s.name }).first().dblclick();
		await until(async () => (await tabColor(s.name)) !== null, 4000);
	}
}

try {
	for (const style of ['classic', 'rounded', 'pill']) {
		await page.goto(`http://localhost:${port}/`);
		await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
		await setPref('tabStyle', style);
		await setPref('tabColors', 'folder-icons');
		await page.reload();
		await page.waitForSelector('.card-main', { timeout: 30000 });
		await openAll();
		if (style === 'classic') {
			check('folder tab colour', (await tabColor('db-01')) === '#ef4444', await tabColor('db-01'));
			check('nearer folder icon colour wins over a tab colour further up', (await tabColor('web-01')) === '#3b82f6', await tabColor('web-01'));
			check('folder icon colour', (await tabColor('test-01')) === '#22c55e');
			check('own colour', (await tabColor('router')) === '#a855f7');
			check('nothing: no colour', (await tabColor('nas')) === '');
		}
		await page.locator('.tabs-scroll .tab', { hasText: 'web-01' }).first().click();
		await page.mouse.move(600, 500);
		await shot(`${style}${suffix}`);
	}
	// Only tab colours set: the icon colours drop out.
	await setPref('tabColors', 'set');
	await page.reload();
	await page.waitForSelector('.card-main', { timeout: 30000 });
	await openAll();
	check('set: icon colours ignored, walks up to the tab colour', (await tabColor('web-01')) === '#ef4444' && (await tabColor('test-01')) === '');
	// The folder menu sets one.
	await page.locator('.folder-header', { hasText: 'Lab' }).first().click({ button: 'right' });
	await page.locator('.context-item', { hasText: 'Tab colour' }).first().click();
	await page.locator('.context-tabcolor').waitFor({ timeout: 3000 });
	await shot(`folder-menu${suffix}`, '.context-menu');
	await page.locator('.context-tabcolor .swatch[aria-label="teal"]').click();
	check('folder menu sets the colour', await until(async () => (await tabColor('test-01')) === '#14b8a6', 3000), await tabColor('test-01'));
	// Off.
	await setPref('tabColors', 'off');
	await page.reload();
	await page.waitForSelector('.card-main', { timeout: 30000 });
	await openAll();
	check('off: no colours', (await tabColor('router')) === '' && (await tabColor('db-01')) === '');
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.message}`);
} finally {
	await browser.close();
	await stopVite(vite);
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
