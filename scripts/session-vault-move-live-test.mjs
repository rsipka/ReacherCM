/**
 * Move sessions to another vault, in a browser page with a stand-in for
 * Tauri: the session menu's Move to page and the Move dialog for several
 * selected sessions both open the Move to another vault dialog.
 *
 * What it proves:
 *   - Move to has "Another vault…" when there is a vault besides Private.
 *   - The dialog lists Private and the vaults, the session's own one off.
 *   - Picking a vault lists only that vault's folders.
 *   - The copy credentials box shows for a session with a saved credential,
 *     a shared vault warns, and Move sends the vault, folder and choice.
 *   - Several selected sessions go through the Move dialog the same way.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/session-vault-move-live-test.mjs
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



const auth = { type: 'Password', password: 'x' };
const VAULTS = [
	{ id: 'v-home', name: 'Homelab', vaultType: 'private', secretCount: 4 },
	{ id: 'v-team', name: 'Ops team', vaultType: 'shared', memberCount: 3, secretCount: 12 }
];
const FOLDERS = [
	{ id: 'f-mine', name: 'Servers', parent_id: null, vault_id: null },
	{ id: 'f-team', name: 'Routers', parent_id: null, vault_id: 'v-team' },
	{ id: 'f-team2', name: 'Switches', parent_id: null, vault_id: 'v-team' },
	{ id: 'f-home', name: 'Lab', parent_id: null, vault_id: 'v-home' }
];
const SESSIONS = [
	{ id: 's1', name: 'web-01', host: '10.0.0.10', port: 22, username: 'admin', auth_method: auth, folder_id: 'f-mine', tags: [], credential_id: 'c1', credential: { id: 'c1', name: 'Admin', missing: false } },
	{ id: 's2', name: 'web-02', host: '10.0.0.11', port: 22, username: 'admin', auth_method: auth, folder_id: 'f-mine', tags: [] },
	{ id: 's3', name: 'nas', host: '10.0.0.12', port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [], vault_id: 'v-home' }
];
const CREDS = [{ id: 'c1', name: 'Admin', username: 'admin', auth_method: auth }];

const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
const { devices } = await import('playwright').catch(() => createRequire(import.meta.url)('playwright'));

async function open(device) {
	const scale = device.isMobile ? {} : { deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 };
	const ctx = await browser.newContext({ ...device, ...scale, colorScheme: 'dark' });
	const page = await ctx.newPage();
	await page.addInitScript(() => {
		localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme: 'dark' }));
	});
	const calls = [];
	page.on('pageerror', (e) => console.log(`  page error: ${e.stack}`));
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
			case 'session_list_folders':
				return FOLDERS;
			case 'session_move_to_vault':
				return { moved: args.sessionIds.length, skipped: 0, credentials_copied: args.copyCredentials ? 1 : 0, credentials_unlinked: 0 };
			case 'vault_list':
				return VAULTS;
			case 'saved_credential_list':
				return CREDS;
			case 'vault_duplicates':
			case 'wireguard_list':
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

	page.calls = calls;
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.tabbar', { timeout: 30000 });
	if ((await page.locator('.session-card').count()) === 0) {
		const btn = page.locator('[aria-label="Sessions"], .sessions-btn, button[title="Sessions"]').first();
		if (await btn.count()) await btn.click();
	}
	const alpha = page.locator('.folder-header, .folder-row', { hasText: 'Servers' }).first();
	await until(async () => (await alpha.count()) > 0, 10000);
	if ((await page.locator('.session-card', { hasText: 'web-01' }).count()) === 0 && (await alpha.count())) await alpha.click();
	return page;
}
async function shot(page, name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(300);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}
const menuText = async (page) => (await page.locator('.context-menu').innerText()).replace(/\s+/g, ' ');
const moveRow = (page) => page.locator('.context-menu .context-sub', { hasText: 'Move to' });

const dialog = (page) => page.locator('.modal', { hasText: 'Move to another vault' });
const lastCall = (page, cmd) => [...page.calls].reverse().find((c) => c.cmd === cmd);

try {
	console.log('one session, from its menu');
	const page = await open({ viewport: { width: 1100, height: 760 } });
	const card = page.locator('.session-card', { hasText: 'web-01' }).first();
	check('the session list shows', await until(async () => (await card.count()) === 1));
	await card.click({ button: 'right' });
	await moveRow(page).click();
	const text = await menuText(page);
	check('Move to has Another vault', /Another vault/.test(text), text);
	await shot(page, 'menu');
	await page.locator('.context-menu .context-item', { hasText: 'Another vault' }).click();
	check('the dialog opens', await until(async () => (await dialog(page).count()) === 1, 3000));
	const d = dialog(page);
	const option = (name) => d.locator('.vm-option', { hasText: name });
	check('it lists Private and both vaults', (await option('Private (this device)').count()) === 1 && (await option('Homelab').count()) === 1 && (await option('Ops team').count()) === 1);
	check("the session's own vault is off", await option('Private (this device)').isDisabled());
	await option('Ops team').click();
	const folders = await d.locator('#vm-folder option').allInnerTexts();
	check("only the vault's folders are offered", folders.includes('Routers') && folders.includes('Switches') && !folders.includes('Lab') && !folders.includes('Servers'), folders.join(', '));
	check('a linked credential offers copying, on', await d.locator('.vm-check input').isChecked());
	check('a shared vault warns', /Everyone in this shared vault/.test(await d.innerText()));
	await d.locator('#vm-folder').selectOption('f-team');
	await shot(page, 'dialog-shared');
	await d.locator('button', { hasText: /^Move \(1\)$/ }).click();
	const call = lastCall(page, 'session_move_to_vault');
	check('Move sends vault, folder and the copy choice', call && call.args.vaultId === 'v-team' && call.args.folderId === 'f-team' && call.args.copyCredentials === true && call.args.sessionIds.join() === 's1', JSON.stringify(call));
	check('the dialog closes', await until(async () => (await dialog(page).count()) === 0, 3000));

	console.log('\nseveral selected, through the Move dialog');
	const c2 = page.locator('.session-card', { hasText: 'web-02' }).first();
	await sleep(500);
	await card.click({ modifiers: ['Control'] }).catch((e) => console.log('  c1 click: ' + e.message.split('\n')[0]));
	await sleep(200);
	await c2.click({ position: { x: 90, y: 12 } }).catch((e) => console.log('  c2 click: ' + e.message.split('\n')[0]));
	await sleep(200);
	check('both are selected', /Selected: 2/.test(await page.locator('.bulk-count').innerText().catch(() => '')));
	const bulkMove = page.locator('.bulk-bar button[aria-label="Move to"]');
	if (!(await until(async () => (await bulkMove.count()) === 1, 3000))) {
		check('selection bar shows', false, await page.locator('body').innerText().then((t) => t.slice(0, 400)));
	} else {
		await bulkMove.click();
		const vaultRow = page.locator('.modal .move-option', { hasText: 'Another vault' });
		check('the Move dialog offers Another vault', await until(async () => (await vaultRow.count()) === 1, 3000));
		await vaultRow.click();
		check('it opens the vault dialog', await until(async () => (await dialog(page).count()) === 1, 3000));
		await dialog(page).locator('.vm-option', { hasText: 'Homelab' }).click();
		check('no shared warning for a personal vault', !/Everyone in this shared vault/.test(await dialog(page).innerText()));
		await dialog(page).locator('.vm-check input').uncheck();
		check('unticked says the login stays', /keep their own login/.test(await dialog(page).innerText()));
		await shot(page, 'dialog-many');
		const go = dialog(page).locator('.modal-actions button, button', { hasText: /^Move \(\d+\)$/ }).last();
		check('the button counts both', (await go.innerText()).trim() === 'Move (2)', await go.innerText());
		await go.click();
		const many = lastCall(page, 'session_move_to_vault');
		check('Move sends both, no folder, no copying', many && many.args.sessionIds.length === 2 && many.args.vaultId === 'v-home' && many.args.folderId === null && many.args.copyCredentials === false, JSON.stringify(many));
	}
	await page.context().close();

	console.log('\nphone');
	const phone = await open(devices['Pixel 7']);
	const pcard = phone.locator('.session-card', { hasText: 'web-01' }).first();
	check('the phone list shows', await until(async () => (await pcard.count()) === 1));
	await pcard.click({ button: 'right' });
	await moveRow(phone).click();
	await phone.locator('.context-menu .context-item', { hasText: 'Another vault' }).click();
	check('the dialog opens on a phone', await until(async () => (await dialog(phone).count()) === 1, 3000));
	await dialog(phone).locator('.vm-option', { hasText: 'Ops team' }).click();
	await shot(phone, 'phone');
} finally {
	await browser.close();
	vite.kill();
}
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
