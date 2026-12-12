/**
 * This computer's Atuin history in the real app, in a browser page with a
 * stand-in for Tauri: a local shell tab, the app's own history, and an
 * Atuin file that answers searches.
 *
 * What it proves:
 *   - The command picker on a local shell tab lists Atuin's commands after
 *     the app's own, each once, marked "this computer · atuin".
 *   - Settings > Sessions > History "Atuin history from this computer" off
 *     takes them out of the picker.
 *   - The History panel offers Atuin as a source; its commands show with
 *     their host, folder and exit, can be copied and pasted but not
 *     forgotten, and Show run lists the rest of that shell.
 *
 * Needs Playwright's Chromium; skips cleanly without it. Starts `vite dev`
 * on a free port. SHOT_DIR=<folder> saves screenshots.
 *
 * Run: node scripts/atuin-local-live-test.mjs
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


const now = Date.now();
const HISTORY = [
	{ text: 'systemctl status nginx', at: now - 60_000, exit: 3 },
	{ text: 'git pull --rebase', at: now - 5 * 60_000, exit: 0 },
	{ text: 'systemctl status nginx', at: now - 2 * 3600_000, exit: 0 },
	{ text: 'journalctl -u nginx -f', at: now - 26 * 3600_000, exit: 0 },
	{ text: 'git pull --rebase', at: now - 3 * 86400_000, exit: 0 },
	{ text: 'df -h', at: now - 4 * 86400_000, exit: 0 }
].map((h, i) => ({
	kind: 'command', id: `command-${i + 1}`, run: i < 3 ? 'run-1' : 'run-2', at: h.at, text: h.text, cwd: '~', exit: h.exit, redacted: false,
	sessionId: null, name: 'web-01', host: 'web-01.example.com', protocol: 'ssh', device: 'laptop'
}));

/** This computer's Atuin history, newest first; one command synced from
 *  another computer. */
const ATUIN = [
	{ text: 'cargo test --lib', at: now - 2 * 60_000, exit: 101, session: 'shell-a', host: 'laptop' },
	{ text: 'git pull --rebase', at: now - 10 * 60_000, exit: 0, session: 'shell-a', host: 'laptop' },
	{ text: 'docker compose up -d', at: now - 3 * 3600_000, exit: 0, session: 'shell-b', host: 'desktop' },
	{ text: 'cargo test --lib', at: now - 5 * 3600_000, exit: 0, session: 'shell-a', host: 'laptop' },
	{ text: 'export API_TOKEN=********', at: now - 6 * 3600_000, exit: 0, session: 'shell-a', host: 'laptop', redacted: true }
].map((h, i) => ({ id: `a${i}`, durationMs: 1200, cwd: '~/src/app', user: 'alice', redacted: false, ...h }));

const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const page = await browser.newPage({ viewport: { width: 1200, height: 760 }, deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
await page.addInitScript(() => {
	localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: [], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false }));
});
const calls = [];
const listens = [];
page.on('pageerror', (e) => console.log(`  page error: ${e.message}\n${e.stack?.split('\n').slice(0, 4).join('\n')}`));
await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
	calls.push({ cmd, args });
	if (cmd === 'plugin:event|listen') listens.push(args);
	switch (cmd) {
		case 'plugin:event|listen':
			return args.handler;
		case 'pty_spawn':
			return args.id ?? null;
		case 'vault_has_identity':
		case 'credential_has_master_password':
		case 'vault_auto_unlock':
			return true;
		case 'vault_is_locked':
		case 'vault_is_held':
			return false;
		case 'history_atuin_status':
			return { path: '/home/alice/.local/share/atuin/history.db', commands: ATUIN.length, error: null };
		case 'history_atuin_search': {
			const q = args.query;
			const words = (q.text ?? '').toLowerCase().split(/\s+/).filter(Boolean);
			let list = ATUIN.filter((h) => words.every((w) => h.text.toLowerCase().includes(w)));
			if (q.session) list = list.filter((h) => h.session === q.session).reverse();
			if (q.unique) list = list.filter((h, i) => !h.redacted && list.findIndex((x) => x.text === h.text) === i);
			return list;
		}
		case 'history_search': {
			const q = (args.query.text ?? '').trim().toLowerCase();
			return HISTORY.filter((h) => !q || h.text.toLowerCase().includes(q));
		}
		case 'session_list':
		case 'session_list_folders':
		case 'vault_list':
		case 'vault_duplicates':
		case 'ssh_list_connections':
		case 'snippet_list':
		case 'theme_list_installed':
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
	window.__callbacks = callbacks;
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

const written = () => calls.filter((c) => c.cmd === 'pty_write').map((c) => new TextDecoder().decode(new Uint8Array(c.args.data))).join('');
const rows = () => page.locator('.picker .row .cmd').allInnerTexts();
/** Output from the shell, as the backend's event brings it. */
async function shell(text) {
	const listen = listens.find((l) => /-data-/.test(l.event));
	await page.evaluate(([id, event, payload]) => window.__callbacks.get(id)?.({ event, id: 0, payload }), [listen.handler, listen.event, text]);
	await sleep(100);
}
async function shot(name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(300);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}

try {
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.tabbar', { timeout: 30000 });
	await page.locator('.new-tab-btn').last().click();
	check('a local shell starts', await until(() => calls.some((c) => c.cmd === 'pty_spawn')));
	await page.locator('.terminal-wrapper.active .xterm').click();
	const setting = (k, v) => page.evaluate(async ([k, v]) => (await import('/src/lib/state/settings.svelte.ts')).updateSetting(k, v), [k, v]);
	await setting('commandPicker', 'center');

	console.log('\ncommand picker');
	await page.keyboard.press('Control+Shift+R');
	check('the picker opens', await until(async () => (await rows()).length > 0, 5000));
	const want = ['systemctl status nginx', 'git pull --rebase', 'journalctl -u nginx -f', 'df -h', 'cargo test --lib', 'docker compose up -d'];
	check('Atuin follows the app, each once, secrets left out', await until(async () => JSON.stringify(await rows()) === JSON.stringify(want), 5000), JSON.stringify(await rows()));
	const marks = await page.locator('.picker .row .where.server').allInnerTexts();
	check('marked as this computer', marks.length === 2 && marks.every((m) => m === 'this computer · atuin'), JSON.stringify(marks));
	const unique = calls.find((c) => c.cmd === 'history_atuin_search');
	check('asks Atuin for each command once', unique?.args.query.unique === true);
	await shot('picker');
	await page.keyboard.type('cargo');
	check('typing filters Atuin too', await until(async () => JSON.stringify(await rows()) === JSON.stringify(['cargo test --lib']), 5000), JSON.stringify(await rows()));
	await page.keyboard.press('Enter');
	check('Enter pastes it', await until(() => written() === 'cargo test --lib'), JSON.stringify(written()));

	console.log('\nturned off');
	await setting('atuinLocal', false);
	await page.locator('.terminal-wrapper.active .xterm').click();
	await page.keyboard.press('Control+Shift+R');
	await until(async () => (await rows()).length > 0, 5000);
	await sleep(400);
	check('off: no Atuin rows', (await page.locator('.picker .row .where.server').count()) === 0);
	await page.keyboard.press('Escape');
	await setting('atuinLocal', true);

	console.log('\nHistory panel');
	await page.locator('.terminal-wrapper.active .xterm').click();
	await page.keyboard.press('Control+Shift+H');
	const source = page.locator('.history select[aria-label="Source"]');
	check('the panel offers Atuin as a source', await until(async () => (await source.count()) === 1, 5000));
	await source.selectOption('atuin');
	const hits = () => page.locator('.history .hit code.text').allInnerTexts();
	check('lists Atuin, newest first', await until(async () => (await hits()).length === ATUIN.length, 5000), JSON.stringify(await hits()));
	check('the kind filter is hidden for Atuin', (await page.locator('.history select[aria-label="Kind"]').count()) === 0);
	check('no Forget on Atuin rows', (await page.locator('.history .hit .danger').count()) === 0);
	const meta = (await page.locator('.history .run .meta').allInnerTexts()).map((m) => m.replace(/\s+/g, ' '));
	check('grouped by shell with the host', meta[0]?.startsWith('Atuin · laptop') && meta.some((m) => m.startsWith('Atuin · desktop')), JSON.stringify(meta));
	check('a failed command shows its exit', (await page.locator('.history .hit').first().locator('.exit').innerText()) === 'exit 101');
	check('a masked one says so', (await page.locator('.history .hit .redacted').count()) === 1);
	await shot('panel');
	await page.locator('.history .query').fill('cargo');
	check('searching asks Atuin', await until(async () => (await hits()).length === 2, 5000), JSON.stringify(await hits()));
	await page.locator('.history .hit').first().getByText('Show whole session').click();
	const items = () => page.locator('.history .transcript .item').allInnerTexts();
	check('Show run lists that shell, oldest first', await until(async () => (await items()).length === 4, 5000), JSON.stringify(await items()));
	check('no Forget run for Atuin', (await page.locator('.history .bar .danger').count()) === 0);
	await shot('panel-run');
	await page.keyboard.press('Escape');
	await sleep(200);

	console.log('\nthe choice is kept');
	await page.locator('.terminal-wrapper.active .xterm').click();
	await page.keyboard.press('Control+Shift+H');
	check('reopens on Atuin', await until(async () => (await source.count()) === 1 && (await source.inputValue()) === 'atuin', 5000));
	await page.keyboard.press('Escape');
} finally {
	await browser.close();
	vite.kill();
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
