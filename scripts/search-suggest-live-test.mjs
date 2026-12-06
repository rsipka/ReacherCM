/**
 * Suggestions in the Sessions search, in a browser page with a stand-in for
 * Tauri.
 *
 * What it proves:
 *   - Typing "ta" offers tag:, and taking it offers the tags, with their
 *     markers and counts; ↓ and Enter put one in, and the list filters.
 *   - type:, folder:, is: and -tag: filter as they say.
 *   - Ctrl+Space lists every key; Esc closes the list.
 *   - A tap on a suggestion takes it on a phone-sized touch screen.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/search-suggest-live-test.mjs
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
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);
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
const vite = spawn('npx', ['vite', 'dev', '--port', String(port), '--strictPort'], { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'], detached: process.platform !== 'win32' });
// npx starts vite as a child of its own: stop the whole group.
const stopVite = () => {
	try {
		if (process.platform !== 'win32') process.kill(-vite.pid);
		else vite.kill();
	} catch {
		vite.kill();
	}
};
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
	stopVite();
	process.exit(1);
}




const auth = { type: 'Password', password: 'x' };
const S = (id, name, host, extra = {}) => ({ id, name, host, port: 22, username: 'admin', auth_method: auth, folder_id: null, tags: [], ...extra });
const SESSIONS = [
	S('s1', 'web-01', '10.0.0.10', { tags: ['production', 'web'], folder_id: 'f1' }),
	S('s2', 'web-02', '10.0.0.11', { tags: ['production', 'web'], folder_id: 'f1', favorite: true }),
	S('s3', 'db-01', '10.0.0.20', { tags: ['production', 'database'], folder_id: 'f2' }),
	S('s4', 'lab-box', '10.0.0.30', { tags: ['lab'], folder_id: 'f3' }),
	S('s5', 'win-desk', '10.0.0.40', { kind: 'rdp', port: 3389, tags: ['lab', 'windows'], folder_id: 'f3' })
];
const FOLDERS = [
	{ id: 'f1', name: 'Office', parent_id: null, vault_id: null },
	{ id: 'f2', name: 'Databases', parent_id: 'f1', vault_id: null },
	{ id: 'f3', name: 'Home lab', parent_id: null, vault_id: null }
];
const STYLES = [{ vaultId: null, styles: [
	{ name: 'production', shape: 'circle', color: 'red' },
	{ name: 'lab', shape: 'square', color: 'green' },
	{ name: 'web', shape: 'hexagon', color: 'blue' }
] }];

async function openPage(options) {
	const ctx = await browser.newContext(options);
	const page = await ctx.newPage();
	page.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
	await page.addInitScript(() => {
		localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme: 'dark' }));
	});
	await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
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
			case 'tag_styles_list':
				return STYLES;
			case 'saved_credential_list':
			case 'credential_folder_list':
			case 'vault_list':
			case 'vault_duplicates':
			case 'ssh_list_connections':
			case 'snippet_list':
			case 'theme_list_installed':
			case 'theme_fetch_registry':
			case 'plugin:window|available_monitors':
			case 'password_history_list':
			case 'ssh_key_list':
			case 'pwmanager_status':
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
	await page.goto(`http://localhost:${port}/`);
	return page;
}

const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
try {
	const page = await openPage({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
	const input = page.locator('.search-input');
	await input.waitFor({ timeout: 20000 });
	await until(async () => (await page.locator('.session-card, [data-session-id]').count()) >= 5 || (await page.getByText('lab-box').count()) > 0);
	const items = () => page.locator('.search-suggest-item').allInnerTexts().then((a) => a.map((t) => t.replace(/\s+/g, ' ').trim()));
	const shown = async () => {
		const names = [];
		for (const n of ['web-01', 'web-02', 'db-01', 'lab-box', 'win-desk']) if (await page.locator('.session-list').getByText(n, { exact: true }).first().isVisible().catch(() => false)) names.push(n);
		return names;
	};
	const clipFor = (name) =>
		name.endsWith('-found') ? { x: 0, y: 0, width: 1280, height: 800 } : name.startsWith('palette') ? { x: 300, y: 0, width: 700, height: 520 } : { x: 0, y: 0, width: 420, height: 440 };
	async function shot(name) {
		if (!process.env.SHOT_DIR) return;
		await sleep(250);
		await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png`, clip: clipFor(name) });
	}

	await input.click();
	await input.pressSequentially('t');
	check('one letter offers nothing', (await page.locator('.search-suggest').count()) === 0);
	await input.pressSequentially('a');
	check('"ta" offers tag:', eq(await items(), ['tag: Sessions with a tag']), JSON.stringify(await items()));
	await shot('keys');
	await page.keyboard.press('Tab');
	check('Tab takes tag:', (await input.inputValue()) === 'tag:');
	check('tag: offers the tags with counts', (await items()).join('|') === 'production 3|lab 2|web 2|database 1|windows 1', JSON.stringify(await items()));
	check('styled tags show a marker', (await page.locator('.search-suggest-item').first().locator('svg').count()) === 1);
	await shot('tags');
	await input.pressSequentially('l');
	check('typing narrows the tags', eq(await items(), ['lab 2']), JSON.stringify(await items()));
	await page.keyboard.press('Enter');
	check('Enter puts the tag in', (await input.inputValue()) === 'tag:lab ', JSON.stringify(await input.inputValue()));
	check('list closes after a value', (await page.locator('.search-suggest').count()) === 0);
	check('tag:lab filters', eq(await shown(), ['lab-box', 'win-desk']), JSON.stringify(await shown()));

	await input.pressSequentially('ty');
	await page.keyboard.press('Enter');
	check('Enter on a key with nothing picked does not take it', (await input.inputValue()) === 'tag:lab ty');
	await page.keyboard.press('ArrowDown');
	await page.keyboard.press('Enter');
	check('↓ Enter takes type:', (await input.inputValue()) === 'tag:lab type:');
	check('type: offers the session types', (await items()).join('|') === 'SSH ssh 4|RDP rdp 1', JSON.stringify(await items()));
	await input.pressSequentially('rd');
	await page.keyboard.press('Enter');
	check('type:rdp filters', eq(await shown(), ['win-desk']), JSON.stringify(await shown()));

	await input.fill('');
	await input.pressSequentially('folder:off');
	check('folder: offers folders', eq(await items(), ['Office']), JSON.stringify(await items()));
	await page.keyboard.press('Enter');
	check('folder: includes subfolders', eq(await shown(), ['web-01', 'web-02', 'db-01']), JSON.stringify(await shown()));
	await input.pressSequentially('-tag:');
	check('negated values say not', (await items())[0]?.startsWith('not '), JSON.stringify(await items()));
	await input.pressSequentially('data');
	await page.keyboard.press('Enter');
	check('-tag: leaves out', eq(await shown(), ['web-01', 'web-02']), JSON.stringify(await shown()));
	await input.pressSequentially('is:fa');
	await page.keyboard.press('Tab');
	check('is:favorite filters', (await input.inputValue()) === 'folder:Office -tag:database is:favorite ' && eq(await shown(), ['web-02']), JSON.stringify([await input.inputValue(), await shown()]));

	await input.fill('tag:lab AND type:rdp OR is:favorite');
	await page.waitForTimeout(100);
	check('list: AND binds before OR', eq(await shown(), ['web-02', 'win-desk']), JSON.stringify(await shown()));
	await input.fill('');
	await page.keyboard.press('Control+Space');
	check('Ctrl+Space lists all keys', (await items()).length === 4, JSON.stringify(await items()));
	await shot('all-keys');
	await page.keyboard.press('Escape');
	check('Esc closes', (await page.locator('.search-suggest').count()) === 0);
	await input.pressSequentially('folder:');
	check('typing again opens it', (await items()).length === 3, JSON.stringify(await items()));
	await input.fill('/web/');
	check('a regex gets no suggestions', (await page.locator('.search-suggest').count()) === 0);

	// The top bar search (command palette) takes the same filters.
	await input.fill('');
	await page.keyboard.press('Escape');
	await page.locator('body').click({ position: { x: 900, y: 600 } });
	await page.keyboard.press('Control+Shift+P');
	const pal = page.locator('.palette input');
	await pal.waitFor({ timeout: 5000 });
	const rows = () => page.locator('.palette .row').allInnerTexts().then((a) => a.map((t) => t.replace(/\s+/g, ' ').trim()));
	await pal.pressSequentially('ta');
	check('palette: "ta" offers tag: at the end', (await rows()).at(-1)?.startsWith('tag:'), JSON.stringify(await rows()));
	await page.keyboard.press('Tab');
	check('palette: Tab takes tag:', (await pal.inputValue()) === 'tag:');
	check('palette: tag values on top', (await rows())[0]?.startsWith('production'), JSON.stringify(await rows()));
	await shot('palette-tags');
	await pal.pressSequentially('la');
	await page.keyboard.press('Enter');
	check('palette: Enter puts the tag in, stays open', (await pal.inputValue()) === 'tag:lab ' && (await page.locator('.palette').count()) === 1);
	const sessionRows = async () => (await rows()).filter((r) => /admin@/.test(r)).map((r) => r.split(' ')[0]);
	check('palette: tag:lab lists its sessions', eq(await sessionRows(), ['lab-box', 'win-desk']), JSON.stringify(await rows()));
	await pal.pressSequentially('win');
	check('palette: text narrows within the tag', eq(await sessionRows(), ['win-desk']), JSON.stringify(await rows()));
	await shot('palette');
	await pal.fill('type:ssh -folder:office');
	await page.waitForTimeout(100);
	check('palette: type: and -folder:', eq(await sessionRows(), ['lab-box']), JSON.stringify(await rows()));
	await pal.fill('web 02');
	check('palette: every word must match', eq(await sessionRows(), ['web-02']), JSON.stringify(await rows()));
	await pal.fill('tag:windows OR tag:database');
	await page.waitForTimeout(100);
	check('palette: OR finds either', eq((await sessionRows()).sort(), ['db-01', 'win-desk']), JSON.stringify(await rows()));
	// Actions on everything found.
	await pal.fill('tag:production -tag:database');
	await page.waitForTimeout(100);
	const r1 = await rows();
	check('palette: actions for the found sessions', r1.includes('Open all 2 found sessions') && r1.includes('Run a command on 2 found SSH sessions…') && r1.includes('Show them in the session list') && r1.includes('Authorized keys on 2 found SSH sessions…'), JSON.stringify(r1));
	await shot('palette-found');
	check('palette: per-tag actions hidden with several terms', !r1.some((r) => r.startsWith('Open all tagged')), JSON.stringify(r1));
	await pal.fill('tag:lab');
	await page.waitForTimeout(100);
	check('palette: one tag keeps its own actions', (await rows()).some((r) => r.startsWith('Open all tagged')) && (await rows()).some((r) => r.startsWith('Authorized keys on tagged')) && !(await rows()).some((r) => r.includes('found sessions')), JSON.stringify(await rows()));
	await pal.fill('tag:production -tag:database');
	await page.waitForTimeout(100);
	await page.locator('.palette .row', { hasText: 'Run a command on 2' }).click();
	const runTitle = page.getByText('Run on sessions found by “tag:production -tag:database”');
	check('palette: run opens the run dialog', await runTitle.waitFor({ timeout: 5000 }).then(() => true).catch(() => false));
	check('palette: production sessions ask to type production', await page.getByText(/production/).filter({ hasText: /type/i }).count().then((n) => n > 0).catch(() => false));
	await shot('run-found');
	await page.keyboard.press('Escape');
	await sleep(300);
	await page.keyboard.press('Control+Shift+P');
	await pal.waitFor({ timeout: 5000 });
	await pal.fill('web');
	await page.waitForTimeout(100);
	await page.locator('.palette .row', { hasText: 'Open all 2 found sessions' }).click();
	check('palette: open all asks first', await page.getByText('Open 2 sessions found by “web”?').waitFor({ timeout: 5000 }).then(() => true).catch(() => false));
	await shot('open-found');
	await page.keyboard.press('Escape');
	await sleep(300);
	await page.keyboard.press('Control+Shift+P');
	await pal.waitFor({ timeout: 5000 });
	await pal.fill('tag:lab type:ssh -is:open');
	await pal.fill('folder:office');
	await page.waitForTimeout(100);
	await page.locator('.palette .row', { hasText: 'Show them in the session list' }).click();
	check('palette: show puts the search in the list', (await input.inputValue()) === 'folder:office' && eq(await shown(), ['web-01', 'web-02', 'db-01']), JSON.stringify([await input.inputValue(), await shown()]));
	await input.fill('');
	await page.keyboard.press('Control+Shift+P');
	await pal.waitFor({ timeout: 5000 });
	await pal.fill('root@10.0.0.99');
	check('palette: address offers connect', (await rows())[0]?.includes('10.0.0.99'), JSON.stringify(await rows()));
	await page.keyboard.press('Escape');
	await page.context().close();

	// A phone: tap the suggestion.
	const phone = await openPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: process.env.SHOT_DIR ? 3 : 1, colorScheme: 'dark' });
	const pin = phone.locator('.search-input');
	const visible = await pin.waitFor({ timeout: 20000 }).then(() => true).catch(() => false);
	if (visible) {
		await pin.tap();
		await pin.pressSequentially('tag:w');
		await phone.locator('.search-suggest-item', { hasText: 'windows' }).tap();
		check('tap takes the suggestion', (await pin.inputValue()) === 'tag:windows ', JSON.stringify(await pin.inputValue()));
		check('field keeps the focus', await pin.evaluate((el) => document.activeElement === el));
		await pin.pressSequentially('-tag:');
		if (process.env.SHOT_DIR) {
			await sleep(250);
			await phone.screenshot({ path: `${process.env.SHOT_DIR}/phone.png`, clip: { x: 0, y: 0, width: 390, height: 520 } });
		}
	} else {
		console.log('  SKIP  phone: the session list is not on screen at this size');
	}
} finally {
	await browser.close();
	stopVite();
}

console.log(failures ? `\n${failures} failed` : '\nAll passed');
process.exit(failures ? 1 : 0);
