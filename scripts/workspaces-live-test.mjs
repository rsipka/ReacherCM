/**
 * Saves and opens a multi-monitor workspace in the real app, in browser
 * pages with a stand-in for Tauri (as scripts/float-windows-live-test.mjs):
 * the main window on one screen and a floating window on another.
 *
 * What it proves:
 *   - "All windows and their screens" saves the main window and the floating
 *     one, each with its screen, place and tabs.
 *   - Opening it with nothing open puts the main window back on its screen,
 *     opens its shell there, and opens a floating window on the other
 *     screen with its shell.
 *   - A floating window's layouts button asks the main window to open it.
 *
 * Needs Playwright's Chromium; skips cleanly without it. Starts `vite dev`
 * on a free port. SHOT_DIR=dir saves screenshots.
 *
 * Run: node scripts/workspaces-live-test.mjs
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
const context = await browser.newContext({ viewport: { width: 1300, height: 820 } });
await context.addInitScript(() => {
	localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: [], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false }));
});

/** Windows by label: their page, and their event listeners (id → { event, target }). */
const windows = new Map();
/** What each new window is to show, until it asks (float_window_take). */
const pending = new Map();
const calls = [];

/** Two screens side by side, in physical pixels: the main one, and one to its right. */
const MONITORS = [
	{ name: 'MAIN-1', position: { x: 0, y: 0 }, size: { width: 1920, height: 1080 }, scaleFactor: 1 },
	{ name: 'SIDE-2', position: { x: 1920, y: 0 }, size: { width: 2560, height: 1440 }, scaleFactor: 1 }
].map((m) => ({ ...m, workArea: { position: m.position, size: m.size } }));
/** Where each window is, by label (what outer_position and inner_size answer). */
const geometry = new Map([['main', { x: 100, y: 60, width: 1300, height: 820, maximized: false }]]);

/** Deliver an event as Tauri does: an `Any` listener hears everything; one bound to a window hears global events and those sent to it. */
async function deliver(event, payload, to) {
	for (const [label, w] of windows) {
		const ids = [];
		for (const [id, l] of w.listeners) {
			if (l.event !== event) continue;
			const any = l.target.kind === 'Any';
			const mine = l.target.label === label;
			if (any || to === undefined || (to === label && mine)) ids.push(id);
		}
		if (ids.length === 0) continue;
		await w.page.evaluate(({ ids, event, payload }) => {
			for (const id of ids) window.__mock.fire(id, { event, id, payload });
		}, { ids, event, payload }).catch(() => {});
	}
}

async function openWindow(label, url) {
	const page = await context.newPage();
	const w = { page, listeners: new Map(), closed: false };
	windows.set(label, w);
	page.on('pageerror', (e) => console.log(`  [${label}] page error: ${e.message}${process.env.DEBUG ? '\n' + e.stack : ''}`));
	if (process.env.DEBUG) page.on('console', (m) => console.log(`  [${label}] ${m.type()}: ${m.text()}`));
	await page.exposeBinding('__bridge', async (_src, msg) => {
		const { cmd, args } = msg;
		calls.push({ label, cmd, args });
		switch (cmd) {
			case 'plugin:event|listen':
				w.listeners.set(args.handler, { event: args.event, target: args.target });
				return args.handler;
			case 'plugin:event|unlisten':
				for (const [id, l] of w.listeners) if (l.event === args.event && id === args.eventId) w.listeners.delete(id);
				return null;
			case 'plugin:event|emit':
				void deliver(args.event, args.payload);
				return null;
			case 'plugin:event|emit_to':
				void deliver(args.event, args.payload, typeof args.target === 'string' ? args.target : args.target.label);
				return null;
			case 'float_window_open': {
				let k = 2;
				while (windows.has(`float-${k}`)) k++;
				const l = `float-${k}`;
				pending.set(l, args.payload);
				geometry.set(l, args.rect ? { ...args.rect } : { x: 300, y: 200, width: 1000, height: 680, maximized: false });
				void openWindow(l, `/?float=${l}`);
				return l;
			}
			case 'float_window_take': {
				const p = pending.get(label) ?? null;
				pending.delete(label);
				return p;
			}
			case 'float_window_list':
				return [...windows].filter(([, x]) => !x.closed).map(([l]) => ({ label: l, title: l }));
			case 'plugin:window|close':
				// As Tauri: the page hears it first, and may keep the window.
				void deliver('tauri://close-requested', null, label);
				return null;
			case 'plugin:window|destroy':
				w.closed = true;
				windows.delete(label);
				void page.close();
				return null;
			case 'float_window_place':
				geometry.set(args.label, { ...args.rect });
				return null;
			case 'plugin:window|outer_position': {
				const g = geometry.get(label);
				return { x: g.x, y: g.y };
			}
			case 'plugin:window|inner_size': {
				const g = geometry.get(label);
				return { width: g.width, height: g.height };
			}
			case 'plugin:window|is_maximized':
				return geometry.get(label)?.maximized ?? false;
			case 'plugin:window|is_fullscreen':
				return geometry.get(label)?.fullscreen ?? false;
			case 'plugin:window|is_minimized':
				return false;
			case 'plugin:window|available_monitors':
				return MONITORS;
			case 'pty_spawn':
				return args.id ?? null;
			case 'vault_has_identity':
			case 'credential_has_master_password':
				return true;
			case 'vault_is_locked':
			case 'vault_is_held':
				return false;
			case 'vault_auto_unlock':
				return true;
			case 'session_list':
			case 'session_list_folders':
			case 'vault_list':
			case 'vault_duplicates':
			case 'ssh_list_connections':
			case 'snippet_list':
			case 'theme_list_installed':
			case 'wireguard_list':
			case 'wireguard_running':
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
	await page.addInitScript((label) => {
		const callbacks = new Map();
		let next = 1;
		window.__mock = {
			fire(id, data) {
				callbacks.get(id)?.(data);
			}
		};
		window.__TAURI_INTERNALS__ = {
			metadata: { currentWindow: { label }, currentWebview: { windowLabel: label, label } },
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
	}, label);
	await page.goto(`http://localhost:${port}${url}`);
	return page;
}

async function shot(page, name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(500);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}

const floats = () => [...windows.keys()].filter((l) => l !== 'main');
const spawns = () => calls.filter((c) => c.cmd === 'pty_spawn').length;

try {
	console.log('\nset up: main window on one screen, a floating one on the other');
	const main = await openWindow('main', '/');
	await main.waitForSelector('.tabbar', { timeout: 30000 });
	await main.locator('.new-tab-btn').last().click();
	await main.locator('.new-tab-btn').last().click();
	check('two local shells start', await until(() => spawns() === 2));
	await main.locator('.tabbar .tab').first().click({ button: 'right' });
	await main.getByText('Move to new window', { exact: true }).click();
	check('one moves to a floating window', await until(() => floats().length === 1, 20000));
	const fl = floats()[0];
	const float = windows.get(fl).page;
	check('it shows its tab', await until(async () => (await float.locator('.tabbar .tab').count()) === 1, 20000));
	// The user drags it to the other screen.
	geometry.set(fl, { x: 2100, y: 150, width: 1400, height: 900, maximized: false });
	await deliver('tauri://move', { x: 2100, y: 150 }, fl);
	await sleep(700);

	console.log('\nfloating window: layouts button and +');
	check('a floating window has the layouts button', await float.getByRole('button', { name: 'Layouts' }).isVisible());
	check('and + for a local terminal', (await float.locator('.new-tab-btn').count()) >= 2);

	console.log('\nsave all windows');
	await main.getByRole('button', { name: 'Layouts' }).click();
	await main.getByText('Save or manage layouts…', { exact: true }).click();
	await main.getByText('All windows and their screens').waitFor({ timeout: 5000 });
	const on = await until(() => main.locator('.scope [role="switch"]').getAttribute('aria-checked').then((v) => v === 'true').catch(() => false), 5000);
	check('"All windows" is on, since a floating window is open', on);
	await shot(main, 'dialog-open');
	await main.getByLabel('Save all windows as').fill('Desk');
	await shot(main, 'save-windows');
	await main.getByRole('button', { name: 'Save', exact: true }).click();
	const saved = await until(async () => {
		const raw = await main.evaluate(() => localStorage.getItem('reach-split-layouts'));
		return raw && raw.includes('"Desk"');
	}, 8000);
	check('it is saved', saved);
	const ws = JSON.parse(await main.evaluate(() => localStorage.getItem('reach-split-layouts')))[0].workspace;
	check('with the main window on its screen', ws?.main?.placement?.monitor?.name === 'MAIN-1' && ws.main.tabs.length === 1, JSON.stringify(ws?.main));
	check('and the floating window on the other, where it was put', ws?.windows?.length === 1 && ws.windows[0].placement?.monitor?.name === 'SIDE-2' && ws.windows[0].placement.x === 180, JSON.stringify(ws?.windows));
	await sleep(300);
	await shot(main, 'saved-list');
	check('the list says windows and screens', await main.getByText('Windows: 2 · screens: 2').isVisible());
	await main.keyboard.press('Escape');

	console.log('\nclose everything, then open it');
	await float.getByRole('button', { name: 'Move all tabs to the main window' }).click();
	check('the floating window closes', await until(() => floats().length === 0, 20000));
	await until(async () => (await main.locator('.tabbar .tab').count()) === 2, 10000);
	while ((await main.locator('.tabbar .tab').count()) > 0) {
		await main.locator('.tabbar .tab .tab-close').first().click({ force: true });
		await sleep(300);
	}
	check('no tabs left', await until(async () => (await main.locator('.tabbar .tab').count()) === 0, 5000));
	// The main window was moved meanwhile.
	geometry.set('main', { x: 700, y: 300, width: 900, height: 600, maximized: false });
	const before = spawns();
	const closes = () => calls.filter((c) => c.cmd === 'pty_close').length;
	const closedBefore = closes();
	await main.getByRole('button', { name: 'Layouts' }).click();
	await main.locator('[role="menu"]').getByText('Desk', { exact: true }).click();
	check('the main window goes back to its place', await until(() => calls.some((c) => c.cmd === 'float_window_place' && c.args.label === 'main' && c.args.rect.x === 100 && c.args.rect.y === 60), 8000));
	check('a floating window opens on the other screen', await until(() => floats().length === 1, 20000));
	const reopened = calls.filter((c) => c.cmd === 'float_window_open').pop();
	check('at its place there', reopened?.args.rect?.x === 2100 && reopened.args.rect.y === 150, JSON.stringify(reopened?.args.rect));
	check('both shells start again', await until(() => spawns() === before + 2, 10000));
	const f2 = windows.get(floats()[0]).page;
	const shown = await until(async () => (await main.locator('.tabbar .tab').count()) === 1 && (await f2.locator('.tabbar .tab').count()) === 1, 20000);
	check('one tab in each window', shown);
	check('no shell closed on the way', closes() === closedBefore);

	console.log('\nopen from the floating window');
	const opens = calls.filter((c) => c.cmd === 'float_window_open').length;
	await f2.getByRole('button', { name: 'Layouts' }).click();
	await shot(f2, 'float-layouts-menu');
	await f2.locator('[role="menu"]').getByText('Desk', { exact: true }).click();
	check('the main window opens it', await until(() => calls.filter((c) => c.cmd === 'float_window_open').length === opens + 1, 20000));
	await until(() => floats().length === 2, 10000);
	await sleep(1500);
} finally {
	await browser.close();
	vite.kill();
}

console.log(`\n${failures === 0 ? 'All passed' : `${failures} failed`}`);
process.exit(failures === 0 ? 0 : 1);
