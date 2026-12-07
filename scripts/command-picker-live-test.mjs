/**
 * The quick command picker (Ctrl+Shift+R) in the real app, in a browser
 * page with a stand-in for Tauri: a local shell tab, a session history that
 * answers searches, and the keys of the picker.
 *
 * What it proves:
 *   - The key opens the picker over a terminal, listing each command once,
 *     newest first, with how often it ran.
 *   - Typing searches again; the arrows move; Enter pastes the chosen
 *     command into the tab (bracketed when the shell asks, no Enter).
 *   - Ctrl+Enter pastes and runs it; Esc closes without typing anything.
 *   - Beside the cursor: it opens under the typed command, starts from
 *     what is typed at the prompt, and the chosen command replaces it.
 *   - Settings can put it in the middle or turn it off.
 *
 * Needs Playwright's Chromium; skips cleanly without it. Starts `vite dev`
 * on a free port.
 *
 * Run: node scripts/command-picker-live-test.mjs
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

const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const page = await browser.newPage({ viewport: { width: 1200, height: 760 }, deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
await page.addInitScript(() => {
	localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: [], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false }));
});
const calls = [];
const listens = [];
page.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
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

	console.log('\nopen');
	await page.keyboard.press('Control+Shift+R');
	check('Ctrl+Shift+R opens the picker', await until(async () => (await rows()).length > 0, 5000));
	check('each command once, newest first', JSON.stringify(await rows()) === JSON.stringify(['systemctl status nginx', 'git pull --rebase', 'journalctl -u nginx -f', 'df -h']), JSON.stringify(await rows()));
	check('repeats are counted', (await page.locator('.picker .row').first().locator('.count').innerText()) === '×2');
	check('the search box has the keys', await page.locator('.picker input').evaluate((el) => el === document.activeElement));
	await shot('picker');

	console.log('\nfilter and paste');
	await page.keyboard.type('nginx');
	check('typing searches again', await until(async () => (await rows()).length === 2));
	await page.keyboard.press('ArrowDown');
	await shot('picker-filtered');
	await page.keyboard.press('Enter');
	check('Enter pastes the chosen command without Enter', await until(() => written() === 'journalctl -u nginx -f'), JSON.stringify(written()));
	check('the picker closes', (await page.locator('.picker').count()) === 0);

	console.log('\npaste and run');
	calls.length = 0;
	await page.keyboard.press('Control+Shift+R');
	await until(async () => (await rows()).length > 0, 5000);
	await page.keyboard.press('Control+Enter');
	check('Ctrl+Enter pastes and runs', await until(() => written() === 'systemctl status nginx\r'), JSON.stringify(written()));

	console.log('\nincoming synced history');
	calls.length = 0;
	await page.keyboard.press('Control+Shift+R');
	await until(async () => (await rows()).length > 0, 5000);
	await page.keyboard.press('ArrowDown');
	const selection = page.locator('.picker .row.selected .cmd');
	const selected = await selection.innerText();
	const incoming = { ...HISTORY[0], id: 'command-remote', text: 'printf sync-test', at: now + 1000 };
	HISTORY.unshift(incoming);
	async function historySynced() {
		const handlers = listens.filter((entry) => entry.event === 'history-synced');
		await page.evaluate((ids) => {
			for (const id of ids) window.__callbacks.get(id)?.({ event: 'history-synced', id: 0, payload: null });
		}, handlers.map((entry) => entry.handler));
	}
	await historySynced();
	check('remote command appears in the open picker', await until(async () => (await rows())[0] === incoming.text));
	check('the highlighted command stays selected', (await selection.innerText()) === selected);
	const index = HISTORY.findIndex((entry) => entry.text === selected);
	const [removed] = HISTORY.splice(index, 1);
	await historySynced();
	check('a remote deletion clears the highlight', await until(async () => (await selection.count()) === 0));
	await page.keyboard.press('Control+Enter');
	check('Ctrl+Enter cannot run the replacement row', written() === '');
	HISTORY.shift();
	HISTORY.splice(index - 1, 0, removed);
	await page.keyboard.press('Escape');

	console.log('\nescape');
	calls.length = 0;
	await page.keyboard.press('Control+Shift+R');
	await until(async () => (await rows()).length > 0, 5000);
	await page.keyboard.press('Escape');
	await sleep(200);
	check('Esc closes and types nothing', (await page.locator('.picker').count()) === 0 && written() === '');

	console.log('\nthe terminal menu has it');
	await page.locator('.terminal-wrapper.active .xterm').click({ button: 'right' });
	await page.getByText('Command history…', { exact: true }).first().click();
	check('the right-click menu opens the picker', await until(async () => (await rows()).length > 0, 5000));
	await page.keyboard.press('Escape');
	await sleep(200);

	console.log('\nbeside the cursor');
	await page.locator('.terminal-wrapper.active .xterm').click();
	await shell('\r\n'.repeat(6) + 'user@web:~$ ');
	await page.keyboard.type('gi');
	await shell('gi');
	calls.length = 0;
	await page.keyboard.press('Control+Shift+R');
	check('opens with what is typed', await until(async () => (await page.locator('.picker input').inputValue()) === 'gi', 5000));
	check('it is beside the cursor', await page.locator('.picker.anchored').count() === 1);
	const box = await page.locator('.picker').boundingBox();
	const term = await page.locator('.terminal-wrapper.active .xterm-screen').boundingBox();
	check('under the prompt line, not at the top', box && term && box.y > term.y + 100 && box.x < term.x + 200, JSON.stringify({ box, term }));
	await until(async () => (await rows())[0] === 'git pull --rebase', 5000);
	check('commands starting with it come first', (await rows())[0] === 'git pull --rebase', JSON.stringify(await rows()));
	await shot('picker-cursor');
	await page.keyboard.press('Enter');
	check('replaces what was typed', await until(() => written() === '\x7f\x7fgit pull --rebase'), JSON.stringify(written()));

	console.log('\nin the middle, or off');
	const setPicker = (v) => page.evaluate(async (v) => (await import('/src/lib/state/settings.svelte.ts')).updateSetting('commandPicker', v), v);
	await setPicker('center');
	await page.locator('.terminal-wrapper.active .xterm').click();
	await page.keyboard.press('Control+Shift+R');
	await until(async () => (await rows()).length > 0, 5000);
	check('Centered opens in the middle', (await page.locator('.picker').count()) === 1 && (await page.locator('.picker.anchored').count()) === 0);
	await page.keyboard.press('Escape');
	await sleep(200);
	await setPicker('off');
	await page.locator('.terminal-wrapper.active .xterm').click();
	await page.keyboard.press('Control+Shift+R');
	await sleep(400);
	check('Off: the key does nothing', (await page.locator('.picker').count()) === 0);
	await page.locator('.terminal-wrapper.active .xterm').click({ button: 'right' });
	await sleep(200);
	check('Off: not in the menu', (await page.getByText('Command history…', { exact: true }).count()) === 0);
	await page.keyboard.press('Escape');
	await setPicker('cursor');
} finally {
	await browser.close();
	vite.kill();
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
