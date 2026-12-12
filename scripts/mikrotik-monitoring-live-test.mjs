/**
 * Server monitoring of a MikroTik SSH session, in the real app with a
 * stand-in for Tauri: monitoring starts for it (it used to be off for
 * RouterOS), tells the backend the host is a MikroTik, and the bar shows
 * the router's temperature, voltage and uptime beside CPU, RAM and disk.
 *
 * Needs Playwright's Chromium; skips cleanly without it. Starts `vite dev`
 * on a free port.
 *
 * Run: node scripts/mikrotik-monitoring-live-test.mjs   (SHOT_DIR=… for screenshots)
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



const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const scheme = process.env.SCHEME === 'light' ? 'light' : 'dark';
const ctx = await browser.newContext({ viewport: { width: 1200, height: 720 }, colorScheme: scheme, deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
const page = await ctx.newPage();
await page.addInitScript((theme) => {
	localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, serverMonitoring: true, theme }));
}, scheme);
const auth = { type: 'Password', password: 'x' };
const SESSIONS = [
	{ id: 's1', name: 'Router', host: '10.0.0.1', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [], detected_os: 'mikrotik' }
];
let STATS = {
	cpu: 7, ram: 12, ramTotal: 1073741824, ramUsed: 130023424, disk: 25,
	users: ['admin@ssh (10.0.0.5)', 'admin@winbox (10.0.0.6)'],
	netUp: 2048, netDown: 1536000, temperature: 52, voltage: 23.9, uptime: '1w2d03:04:05'
};
const calls = [];
const listeners = new Map();
page.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
	calls.push({ cmd, args });
	switch (cmd) {
		case 'plugin:event|listen':
			listeners.set(args.handler, args.event);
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
		case 'monitoring_get_stats':
			return STATS;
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
	window.__mock = { fire: (id, data) => callbacks.get(id)?.(data) };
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

async function shot(name, clip) {
	if (!process.env.SHOT_DIR) return;
	await sleep(300);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png`, ...(clip ? { clip } : {}) }).catch(() => {});
}
const connects = () => calls.filter((c) => c.cmd === 'ssh_connect');

try {
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.tabbar', { timeout: 30000 });
	const card = page.locator('.session-card', { hasText: 'Router' }).locator('.card-main');
	check('the session list shows', await until(async () => (await card.count()) === 1));
	await card.dblclick();
	check('it connects', await until(async () => connects().length === 1));
	const start = () => calls.find((c) => c.cmd === 'monitoring_start');
	check('monitoring starts for a MikroTik', await until(async () => !!start()));
	check('as a MikroTik', start()?.args.os === 'mikrotik', JSON.stringify(start()?.args));
	const bar = page.locator('.monitoring-bar');
	check('the bar shows CPU', await until(async () => (await bar.locator('.gauge').count()) === 3));
	const text = (await bar.innerText()).replace(/\s+/g, ' ');
	check('and the temperature', text.includes('52°C'), text);
	// Voltage and uptime give way in a pane this narrow; they show in a wider one.
	check('no voltage or uptime in a narrow pane', !text.includes('23.9 V') && !text.includes('1w2d03:04:05'), text);
	check('and both users', text.includes('2 users'), text);
	console.log(`  bar: ${text}`);
	await page.evaluate(() => document.querySelector('.toast-container')?.remove());
	const box = await bar.boundingBox();
	await shot('bar', { x: box.x, y: box.y - 4, width: box.width, height: box.height + 8 });
	await page.setViewportSize({ width: 1500, height: 720 });
	check('voltage and uptime show in a wide one', await until(async () => { const t = await bar.innerText(); return t.includes('23.9 V') && t.includes('1w2d03:04:05'); }, 3000), await bar.innerText());
	const wide = await bar.boundingBox();
	await shot('bar-wide', { x: wide.x, y: wide.y - 4, width: wide.width, height: wide.height + 8 });
	await bar.locator('.users').hover();
	await sleep(200);
	const tip = await page.locator('.users-tooltip').boundingBox();
	if (tip) await shot('users', { x: Math.max(0, tip.x - 400), y: tip.y - 8, width: tip.width + 420, height: wide.y + wide.height - tip.y + 12 });

	console.log('\ngiving up');
	STATS = { cpu: 0, ram: 0, ramTotal: 0, ramUsed: 0, disk: 0, users: [], netUp: 0, netDown: 0, unavailable: true };
	check('the bar says monitoring is unavailable', await until(async () => (await bar.innerText()).includes('unavailable for this session'), 8000), await bar.innerText());
	check('with no gauges', (await bar.locator('.gauge').count()) === 0);
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.stack ?? e}`);
} finally {
	await browser.close();
	// npx starts vite as a child: end the whole group.
	try { process.kill(-vite.pid); } catch { vite.kill(); }
}
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
