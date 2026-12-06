/**
 * The session menu's Move to submenu, in a browser page with a stand-in for
 * Tauri: desktop right click and the phone bottom sheet.
 *
 * What it proves:
 *   - The main menu no longer lists Move up/down, the folders, New folder or
 *     Remove from folder; one "Move to" row opens them on a page of their own.
 *   - The page has Move up/down, a folder filter once there are many
 *     folders, the session's own folder marked, and Remove from folder.
 *   - Filtering and Enter moves the session; Back returns to the main menu.
 *   - A folder's Icon action opens the picker and saves a logo and colour.
 *   - On a phone the same page opens in the bottom sheet.
 *   - The per-tag rows (open all, run a command, authorized keys) sit on
 *     one Tags page instead of the main menu.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/session-move-menu-live-test.mjs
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
const FOLDERS = ['Alpha', 'Bravo', 'Charlie', 'Delta', 'Echo', 'Foxtrot', 'Golf', 'Hotel', 'India', 'Juliett'].map((name, i) => ({ id: `f${i}`, name, parent_id: null, vault_id: null }));
const SESSIONS = [
	{ id: 's1', name: 'web-01', host: '10.0.0.10', port: 22, username: 'admin', auth_method: auth, folder_id: 'f0', tags: ['production', 'web'] },
	{ id: 's2', name: 'web-02', host: '10.0.0.11', port: 22, username: 'admin', auth_method: auth, folder_id: 'f0', tags: [] }
];
const CREDS = [];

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
	let folders = FOLDERS;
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
			case 'session_list_folders':
				return folders;
			case 'session_set_folder_icon': {
				const folder = folders.find((f) => f.id === args.folderId);
				const updated = { ...folder, icon: args.icon, color: args.color };
				folders = folders.map((f) => f === folder ? updated : f);
				return updated;
			}
			case 'session_move_to_folder':
				return args.sessionIds.length;
			case 'saved_credential_list':
				return CREDS;
			case 'vault_list':
			case 'vault_duplicates':
			case 'ssh_list_connections':
			case 'snippet_list':
			case 'tag_styles_list':
			case 'ssh_key_list':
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
	const alpha = page.locator('.folder-header, .folder-row', { hasText: 'Alpha' }).first();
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

try {
	console.log('desktop');
	const page = await open({ viewport: { width: 1100, height: 760 } });
	const card = page.locator('.session-card', { hasText: 'web-01' }).first();
	check('the session list shows', await until(async () => (await card.count()) === 1));
	await card.click({ button: 'right' });
	check('right click opens the menu', await until(async () => (await page.locator('.context-menu').count()) === 1, 3000));
	let text = await menuText(page);
	check('main menu has one Move to row', (await moveRow(page).count()) === 1, text);
	check('main menu has no Move up/down', !/Move up|Move down/.test(text), text);
	check('main menu lists no folders', !/Bravo|Juliett|New folder|Remove from folder/.test(text), text);
	await shot(page, 'menu');

	await moveRow(page).click();
	text = await menuText(page);
	check('page has Move up and Move down', /Move up/.test(text) && /Move down/.test(text), text);
	check('page lists every folder', FOLDERS.every((f) => text.includes(f.name)), text);
	check('page has New folder and Remove from folder', /New folder/.test(text) && /Remove from folder/.test(text), text);
	check('its own folder is marked and off', await page.locator('.context-menu .context-current', { hasText: 'Alpha' }).isDisabled());
	const filter = page.locator('.context-menu input.context-filter');
	check('many folders get a filter, focused', (await filter.count()) === 1 && (await filter.evaluate((el) => el === document.activeElement)));
	const box = await page.locator('.context-menu').boundingBox();
	check('menu fits on screen', box.y >= 0 && box.y + box.height <= 760, JSON.stringify(box));
	await shot(page, 'move-page');
	await filter.fill('jul');
	check('the filter narrows the list', (await page.locator('.context-menu .context-folder-item').filter({ hasText: /Alpha|Bravo/ }).count()) === 0);
	await shot(page, 'move-filter');
	await filter.press('Enter');
	const moved = page.calls.find((c) => c.cmd === 'session_move_to_folder');
	check('Enter on one match moves it there', moved && moved.args.folderId === 'f9' && moved.args.sessionIds.includes('s1'), JSON.stringify(moved));

	await sleep(300);
	await card.click({ button: 'right' });
	await moveRow(page).click();
	await page.locator('.context-menu .context-back').click();
	text = await menuText(page);
	check('Back returns to the main menu', /Edit/.test(text) && !/Move up/.test(text), text);

	await page.keyboard.press('Escape');

	const folder = page.locator('.folder-header, .folder-row', { hasText: 'Alpha' }).first();
	const picker = page.getByRole('dialog', { name: /Alpha/ });
	await folder.click({ button: 'right' });
	await page.locator('.context-menu').getByRole('button', { name: 'Icon…', exact: true }).click();
	await picker.waitFor({ timeout: 5000 });
	const cisco = picker.getByRole('button', { name: 'Cisco', exact: true });
	check('each shared OS and vendor logo is listed once',
		(await cisco.count()) === 1 && (await picker.getByRole('button', { name: 'Huawei', exact: true }).count()) === 1);
	await cisco.click();
	await picker.getByRole('radio', { name: 'blue', exact: true }).click();
	await picker.getByRole('button', { name: 'Save', exact: true }).click();
	check('Save writes the logo and colour to the selected folder', await until(() =>
		page.calls.some(({ cmd, args }) =>
			cmd === 'session_set_folder_icon' && args.folderId === 'f0' && args.icon === 'os:cisco' && args.color === 'blue'
		)
	));
	check('the folder row displays the saved logo', await until(async () =>
		(await folder.locator('.folder-icon-glyph svg[fill="#3b82f6"]').count()) === 1
	));

	console.log('\ntags');
	await page.mouse.click(1000, 700);
	await until(async () => (await page.locator('.context-menu').count()) === 0, 2000);
	await card.click({ button: 'right' });
	text = await menuText(page);
	const tagsRow = page.locator('.context-menu .context-sub', { hasText: 'Tags' });
	check('main menu has one Tags row', (await tagsRow.count()) === 1, text);
	check('main menu has no per-tag rows', !/tagged/.test(text), text);
	await tagsRow.click();
	text = await menuText(page);
	check('Tags page lists each tag with its actions', /production/.test(text) && /web/.test(text) && (text.match(/Open all/g) || []).length === 2 && (text.match(/Run a command/g) || []).length === 2 && (text.match(/Authorized keys/g) || []).length === 2, text);
	await shot(page, 'tags-page');
	await page.locator('.context-menu .context-item', { hasText: 'Run a command' }).first().click();
	check('Run a command closes the menu', await until(async () => (await page.locator('.context-menu').count()) === 0, 2000));
	await page.context().close();

	console.log('\nphone');
	const phone = await open(devices['Pixel 7']);
	const pcard = phone.locator('.session-card', { hasText: 'web-01' }).first();
	check('the phone list shows', await until(async () => (await pcard.count()) === 1));
	await pcard.click({ button: 'right' });
	check('phone opens the sheet', await until(async () => (await phone.locator('.context-menu.context-sheet').count()) === 1, 3000));
	check('sheet has the Move to row, not the folders', (await moveRow(phone).count()) === 1 && !/Juliett/.test(await menuText(phone)));
	await shot(phone, 'phone-sheet');
	await moveRow(phone).click();
	text = await menuText(phone);
	check('sheet shows the Move to page', /Move up/.test(text) && /Juliett/.test(text), text);
	const pf = phone.locator('.context-menu input.context-filter');
	check('sheet filter does not pop the keyboard', (await pf.count()) === 1 && !(await pf.evaluate((el) => el === document.activeElement)));
	await shot(phone, 'phone-move');
} finally {
	await browser.close();
	vite.kill();
}
console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
