/**
 * Authorized keys on many servers, in a browser page with a stand-in for
 * Tauri.
 *
 * What it proves:
 *   - A tag's menu reads every SSH session with it, without tabs; a session
 *     that would need a typed password is skipped with the reason.
 *   - By key groups one key across servers, marks vault keys, and filters
 *     to keys not in the vault; By server lists each line; Table shows
 *     which key is on which server.
 *   - Remove… opens the remove dialog with the servers the key was seen on.
 *   - The picker selects all sessions with a tag from its chip.
 *   - All users: each user on each server as user@server, a section per
 *     user, a table column per user; a server without root shows its own
 *     user; Remove… under another user starts with that user.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/authorized-overview-live-test.mjs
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





const S = (id, name, host, extra = {}) => ({ id, name, host, port: 22, username: 'admin', auth_method: { type: 'Password', password: 'x' }, folder_id: null, tags: [], ...extra });
const SESSIONS = [
	S('s1', 'web-01', 'web1.example.com', { tags: ['web'], folder_id: 'f1', auth_method: { type: 'Key', key_id: 'k1' } }),
	S('s2', 'web-02', '10.0.0.11', { tags: ['web'], folder_id: 'f1' }),
	S('s3', 'web-03', '10.0.0.12', { tags: ['web'], folder_id: 'f1' }),
	S('s4', 'web-ask', '10.0.0.13', { tags: ['web'], folder_id: 'f1', auth_method: { type: 'Password' } }),
	S('s5', 'db-01', '10.0.0.20', { tags: ['database'], folder_id: 'f2' })
];
const FOLDERS = [
	{ id: 'f1', name: 'Web', parent_id: null, vault_id: null },
	{ id: 'f2', name: 'Databases', parent_id: null, vault_id: null }
];
const STYLES = [{ vaultId: null, styles: [{ name: 'web', shape: 'hexagon', color: 'blue' }, { name: 'database', shape: 'circle', color: 'green' }] }];
const VAULT = [{ id: 'k1', name: 'Laptop key', algo: 'ssh-ed25519', fingerprint: 'SHA256:laptopAAAA', encrypted: false, hasPassphrase: false, publicKey: 'ssh-ed25519 AAAAlaptop', createdAt: 1, origin: 'generated', scope: 'all', devices: [], available: true, tags: [] }];
const E = (line, fp, comment, algo = 'ssh-ed25519', bits = null) => ({ line, options: null, algo, fingerprint: fp, bits, comment, key: `${algo} AAAA${fp.slice(7)}`, warnings: [] });
const F = (entries, path = '/home/admin/.ssh/authorized_keys') => ({ path, mode: '600', exists: true, readable: true, entries, warnings: [] });
const R = (files, user = 'admin') => ({ supported: true, user, source: 'sshd-T', keysCommand: null, files, warnings: [] });
const READ_ALL = {
	'web1.example.com': { supported: true, via: 'root', users: [R([F([E(1, 'SHA256:laptopAAAA', 'me@laptop')])]), R([F([E(1, 'SHA256:deployDDDD', 'deploy-ci')], '/home/deploy/.ssh/authorized_keys')], 'deploy')] },
	'10.0.0.11': { supported: true, via: null, users: [] },
	'10.0.0.12': { supported: true, via: 'sudo', users: [R([F([E(1, 'SHA256:deployDDDD', 'deploy-ci')], '/home/deploy/.ssh/authorized_keys')], 'deploy')] },
	'10.0.0.20': { supported: true, via: 'root', users: [R([F([E(1, 'SHA256:laptopAAAA', 'me@laptop')], '/root/.ssh/authorized_keys')], 'root')] }
};
const REPORTS = {
	'web1.example.com': R([F([E(1, 'SHA256:laptopAAAA', 'me@laptop'), E(2, 'SHA256:ciBBBB', 'ci-deploy')]), F([], '/home/admin/.ssh/authorized_keys2')]),
	'10.0.0.11': R([F([E(1, 'SHA256:laptopAAAA', 'me@laptop'), E(2, 'SHA256:oldCCCC', 'old-admin', 'ssh-rsa', 2048)])]),
	'10.0.0.12': R([F([E(1, 'SHA256:ciBBBB', 'ci-deploy')])]),
	'10.0.0.20': R([F([E(1, 'SHA256:laptopAAAA', 'me@laptop')])])
};

async function openPage(options) {
	const ctx = await browser.newContext(options);
	const page = await ctx.newPage();
	page.on('pageerror', (e) => console.log(`  page error: ${process.env.DEBUG ? e.stack : e.message}`));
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
			case 'ssh_connect':
				conns.set(args.id, args.host);
				if (args.host === '10.0.0.12') await new Promise((r) => setTimeout(r, 300));
				return args.id;
			case 'ssh_authorized_keys_read':
				reads.push(conns.get(args.connectionId));
				return REPORTS[conns.get(args.connectionId)];
			case 'ssh_authorized_keys_read_all':
				return READ_ALL[conns.get(args.connectionId)];
			case 'ssh_disconnect':
				conns.delete(args.connectionId ?? args.id);
				return null;
			case 'session_list':
				return SESSIONS;
			case 'session_list_folders':
				return FOLDERS;
			case 'tag_styles_list':
				return STYLES;
			case 'ssh_key_list':
				return VAULT;
			case 'saved_credential_list':
			case 'credential_folder_list':
			case 'vault_list':
			case 'vault_duplicates':
			case 'ssh_list_connections':
			case 'wireguard_list':
			case 'snippet_list':
			case 'theme_list_installed':
			case 'theme_fetch_registry':
			case 'plugin:window|available_monitors':
			case 'password_history_list':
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

const conns = new Map();
const reads = [];
const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });
try {
	const page = await openPage({ viewport: { width: 1280, height: 820 }, colorScheme: 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
	const shot = async (name) => {
		if (!process.env.SHOT_DIR) return;
		await sleep(250);
		await page.locator('[role="dialog"]').last().screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` });
	};
	const row = page.locator('.session-list').getByText('web-01', { exact: true }).first();
	await row.waitFor({ timeout: 20000 });
	await row.click({ button: 'right' });
	const item = page.getByRole('button', { name: /Authorized keys on tagged “web”/ });
	check('tag menu offers authorized keys', (await item.count()) === 1);
	await item.click();
	const dialog = page.locator('[role="dialog"]').last();
	check('read finishes', await until(async () => /Read 3 of 4 servers/.test(await dialog.innerText())), await dialog.innerText());
	check('each server read once, no tab', eq([...reads].sort(), ['10.0.0.11', '10.0.0.12', 'web1.example.com']), JSON.stringify(reads));
	check('connections closed', await until(async () => conns.size === 0, 2000));
	const text = await dialog.innerText();
	check('summary counts keys and foreign', /3 different keys, 2 not in your vault/.test(text), text);
	const cards = dialog.locator('.entry');
	check('one card per key', (await cards.count()) === 3);
	const laptop = cards.filter({ hasText: 'Laptop key' });
	const first = (await laptop.innerText()).replace(/\s+/g, ' ');
	check('laptop key: vault name, on 2 of 3, servers listed', /Laptop key/.test(first) && /Your key: Laptop key/.test(first) && /on 2 of 3 servers/.test(first) && /web-01/.test(first) && /web-02/.test(first), first);
	check('login key marked on its server', (await laptop.locator('.place.login').innerText()) === 'web-01');
	await shot('by-key');
	await dialog.getByText('Only keys not in your vault').click();
	check('filter to foreign keys', (await cards.count()) === 2);
	await dialog.getByText('Only keys not in your vault').click();

	await dialog.getByRole('tab', { name: 'By server' }).click();
	const servers = await dialog.locator('.server-head').allInnerTexts();
	check('skipped session says why', servers.some((s) => /web-ask/.test(s) && /Skipped/i.test(s) && /no saved login/.test(s)), JSON.stringify(servers));
	check('server line counts', servers.some((s) => /web-02/.test(s) && /admin · keys: 2/.test(s)), JSON.stringify(servers));
	await dialog.locator('.server-head', { hasText: 'web-01' }).click();
	const open = (await dialog.locator('.server-body').innerText()).replace(/\s+/g, ' ');
	check('server lines with session key badge', /This session's key: Laptop key/.test(open) && /authorized_keys2/.test(open) && /No keys in this file/.test(open), open);
	await shot('by-server');

	await dialog.getByRole('tab', { name: 'Table' }).click();
	const heads = await dialog.locator('thead .srv').allInnerTexts();
	check('table has a column per read server', eq(heads.map((h) => h.trim()), ['web-01', 'web-02', 'web-03']), JSON.stringify(heads));
	const cells = await dialog.locator('tbody tr', { hasText: 'Laptop key' }).locator('td').allInnerTexts();
	check('table marks where the key is', eq(cells.map((c) => c.trim()), ['●', '●', '']), JSON.stringify(cells));
	await shot('table');

	await dialog.getByRole('tab', { name: 'By key' }).click();
	await cards.filter({ hasText: 'old-admin' }).getByRole('button', { name: 'Remove…' }).click();
	const remove = page.locator('[role="dialog"]').last();
	await until(async () => /Servers/.test(await remove.innerText()));
	const ticked = await remove.locator('.check.session').evaluateAll((els) => els.filter((e) => e.querySelector('input')?.checked).map((e) => e.querySelector('.name')?.textContent));
	check('remove starts with the servers the key is on', eq(ticked, ['web-02']), JSON.stringify(ticked));
	await remove.getByRole('button', { name: 'Cancel' }).click();
	await sleep(300);
	check('remove dialog closes back to the overview', (await page.locator('[role="dialog"]').count()) === 1);

	await dialog.getByRole('button', { name: 'Change servers' }).click();
	await dialog.locator('.tag-chip', { hasText: 'database' }).click();
	check('tag chip adds its sessions', /Read keys \(5\)/.test(await dialog.innerText()));
	await shot('picker');
	await dialog.locator('.tag-chip', { hasText: 'web' }).click();
	check('chip again takes them out', /Read keys \(1\)/.test(await dialog.innerText()));

	// Every user, as root or through sudo; a server with neither shows its login user.
	await dialog.locator('.tag-chip', { hasText: 'web' }).click();
	await dialog.getByText('All users on each server').click();
	await dialog.getByRole('button', { name: /Read keys/ }).click();
	check('all users: read finishes', await until(async () => /Read 4 of 5 servers/.test(await dialog.innerText())), await dialog.innerText());
	const deployCard = dialog.locator('.entry', { hasText: 'deploy-ci' });
	check('all users: chips name user@server', eq(await deployCard.locator('.place').allInnerTexts(), ['deploy@web-01', 'deploy@web-03']), JSON.stringify(await deployCard.locator('.place').allInnerTexts()));
	check('all users: login key chip outlined only for the login user', eq(await dialog.locator('.entry', { hasText: 'Laptop key' }).locator('.place.login').allInnerTexts(), ['admin@web-01']));
	await shot('all-users');
	await dialog.getByRole('tab', { name: 'By server' }).click();
	const heads2 = await dialog.locator('.server-head').allInnerTexts();
	check('all users: server lines say how', heads2.some((h) => /web-01/.test(h) && /users: 2/.test(h) && /via root/.test(h)) && heads2.some((h) => /web-02/.test(h) && /own user only/.test(h)), JSON.stringify(heads2));
	await dialog.locator('.server-head', { hasText: 'web-01' }).click();
	check('all users: a section per user', eq(await dialog.locator('.user-head').allInnerTexts(), ['admin', 'deploy']));
	await shot('all-users-server');
	await dialog.getByRole('tab', { name: 'Table' }).click();
	const cols = (await dialog.locator('thead .srv').allInnerTexts()).map((h) => h.trim());
	check('all users: a column per user', eq(cols, ['root@db-01', 'admin@web-01', 'deploy@web-01', 'admin@web-02', 'deploy@web-03']), JSON.stringify(cols));
	await dialog.getByRole('tab', { name: 'By key' }).click();
	await deployCard.getByRole('button', { name: 'Remove…' }).click();
	const rm2 = page.locator('[role="dialog"]').last();
	await until(async () => /Servers/.test(await rm2.innerText()));
	const userRadio = rm2.locator('input[type="radio"][value="user"]');
	check('remove under another user starts with that user', (await userRadio.isChecked()) && (await rm2.locator('.indent input').inputValue()) === 'deploy');
	await rm2.getByRole('button', { name: 'Cancel' }).click();
	await sleep(300);
	await until(async () => /Read 4 of 5/.test(await dialog.innerText()));
	await dialog.getByRole('button', { name: 'Change servers' }).click();
	await dialog.getByText('All users on each server').click();
	await dialog.locator('.tag-chip', { hasText: 'web' }).click();

	// Narrow window: the cards wrap, nothing runs off the side.
	await dialog.locator('.tag-chip', { hasText: 'web' }).click();
	await page.setViewportSize({ width: 390, height: 844 });
	await dialog.getByRole('button', { name: /Read keys/ }).click();
	check('narrow: read again finishes', await until(async () => /Read 4 of 5 servers/.test(await dialog.innerText())), await dialog.innerText());
	const over = await dialog.evaluate((d) => [...d.querySelectorAll('.entry')].some((e) => e.scrollWidth > e.clientWidth + 1));
	check('narrow: key cards fit', !over);
	await shot('narrow');
} finally {
	await browser.close();
	stopVite();
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
