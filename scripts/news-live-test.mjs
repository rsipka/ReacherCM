/**
 * The news popup at start and Settings > About > News, in a browser page with
 * a stand-in for Tauri (news_fetch answers a made-up feed).
 *
 * What it proves:
 *   - At start, the items this device has not shown appear, newest first,
 *     expired, future and other-platform ones left out.
 *   - Closing marks them shown: after a reload nothing appears.
 *   - Show news at start off: the feed is not even read at start.
 *   - Settings > About > News > Show lists every current item again; with
 *     none, a notice says so.
 *   - While another dialog has the keyboard (lock screen, password or host
 *     key prompt) the popup waits, and shows once it closes.
 *   - Show waits too for a prompt that opened while the file was read.
 *   - Turning news off cancels a start popup that is still waiting, but
 *     Show keeps working.
 *   - The app's language picks an item's translation.
 *   - Messages from the Sync account's organizations come first, even with
 *     Show news at start off. Closing reports the one-time ones to the
 *     server and never the persistent ones, which are back at the next
 *     start. If the server cannot be told, this device still remembers.
 *   - When the Sync account changes, its messages leave the popup, waiting
 *     or open, and an answer still on its way is dropped. Nothing is
 *     reported, and the next account gets its own messages.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/news-live-test.mjs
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
const ctx = await browser.newContext({ viewport: { width: 1200, height: 760 }, colorScheme: 'dark', deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
const page = await ctx.newPage();
const pad = (n) => String(n).padStart(2, '0');
const day = (offset) => {
	const d = new Date();
	d.setDate(d.getDate() + offset);
	return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};
const ITEMS = [
	{ id: 'old-seen', date: day(-5), title: 'Seen before', body: 'Shown last week.' },
	{ id: 'release', date: day(-1), title: 'Reacher CM 26.12.2 is out', body: '# What changed\n- News in the app\n- Faster start\nRead more at https://example.com/notes', link: 'https://example.com/post', linkLabel: 'Release notes', translations: { cs: { title: 'Vyšlo Reacher CM 26.12.2' } } },
	{ id: 'today', date: day(0), title: 'Maintenance tonight', body: 'The demo server is down from 22:00 to 23:00.' },
	{ id: 'expired', date: day(-40), title: 'Expired' },
	{ id: 'future', date: day(3), title: 'Not yet' },
	{ id: 'windows', date: day(-1), title: 'Windows only', platforms: ['windows'] }
];
let feed = { platform: 'linux', items: ITEMS };
let messages = [];
let account = { server: 'https://sync.example.com/', username: 'alex', deviceId: 'd1' };
let messagesDelay = 0;
let seenFails = false;
let fetchDelay = 0;
const calls = [];
await page.addInitScript(() => {
	if (!localStorage.getItem('reach-settings')) localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: true, seenFeatures: ['devops', 'containers-k8s'], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false, theme: 'dark', newsSeen: ['old-seen'] }));
});
page.on('pageerror', (e) => console.log(`  page error: ${e.message}`, process.env.STACK ? e.stack : ''));
await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
	calls.push({ cmd, args });
	switch (cmd) {
		case 'plugin:event|listen':
			return args.handler;
		case 'news_fetch':
			await sleep(fetchDelay);
			return feed;
		case 'sync_account_messages':
		{
			const answer = account && { account, messages: messages.filter((m) => !args.unseen || m.persistent || !m.seen) };
			await sleep(messagesDelay);
			return answer;
		}
		case 'sync_account_status':
			return account;
		case 'sync_account_sign_out':
			account = null;
			return true;
		case 'sync_account_message_seen':
			if (seenFails) throw new Error('offline');
			messages = messages.map((m) => (m.id === args.id ? { ...m, seen: true } : m));
			return null;
		case 'vault_has_identity':
		case 'credential_has_master_password':
		case 'vault_auto_unlock':
			return true;
		case 'vault_is_locked':
		case 'vault_is_held':
			return false;
		case 'session_list':
		case 'saved_credential_list':
		case 'session_list_folders':
		case 'vault_list':
		case 'vault_duplicates':
		case 'ssh_list_connections':
		case 'snippet_list':
		case 'theme_list_installed':
		case 'theme_fetch_registry':
		case 'wireguard_list':
		case 'wireguard_running':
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

async function shot(name, sel = '[role="dialog"]') {
	if (!process.env.SHOT_DIR) return;
	await sleep(400);
	const el = sel ? page.locator(sel).first() : page;
	await el.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}
const dialog = page.locator('.news');
const titles = () => page.locator('.news h3').allTextContents();
const stored = (key) => page.evaluate((k) => JSON.parse(localStorage.getItem('reach-settings'))[k], key);
const setStored = (patch) =>
	page.evaluate((p) => {
		const s = JSON.parse(localStorage.getItem('reach-settings'));
		localStorage.setItem('reach-settings', JSON.stringify({ ...s, ...p }));
	}, patch);
const fetches = () => calls.filter((c) => c.cmd === 'news_fetch').length;
async function start() {
	calls.length = 0;
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.new-tab-btn', { timeout: 30000 });
}
async function closeDialog() {
	await page.locator('[role="dialog"] button', { hasText: 'Close' }).last().click();
	await until(async () => (await dialog.count()) === 0, 3000);
}

try {
	await start();
	check('the popup appears at start', await until(async () => (await dialog.count()) === 1, 8000));
	check('only new, current items for this platform, newest first', JSON.stringify(await titles()) === JSON.stringify(['Maintenance tonight', 'Reacher CM 26.12.2 is out']), JSON.stringify(await titles()));
	check('the body is drawn as a list with a link', (await page.locator('.news .item .bullet').count()) === 2 && (await page.locator('.news a', { hasText: 'https://example.com/notes' }).count()) === 1);
	check('the item link has its label', (await page.locator('.news button.link', { hasText: 'Release notes' }).count()) === 1);
	await shot('popup');
	await closeDialog();
	check('closing marks them shown', JSON.stringify(await stored('newsSeen')) === JSON.stringify(['old-seen', 'today', 'release']), JSON.stringify(await stored('newsSeen')));

	await start();
	await sleep(4500);
	check('after a reload nothing appears', (await dialog.count()) === 0 && fetches() === 1);

	feed = { platform: 'linux', items: [...ITEMS, { id: 'newer', date: day(0), title: 'One more' }] };
	await setStored({ showNews: false });
	await start();
	await sleep(4500);
	check('with Show news at start off the feed is not read', fetches() === 0 && (await dialog.count()) === 0);

	await page.keyboard.press('Control+,');
	await page.locator('text=About').first().click().catch(() => {});
	const show = page.locator('.setting-row', { hasText: 'Show news at start' }).locator('button', { hasText: 'Show' });
	await show.waitFor({ timeout: 5000 });
	await shot('settings-row', '.setting-row:has-text("Show news at start")');
	await show.click();
	check('Settings > About > Show lists every current item', await until(async () => JSON.stringify(await titles()) === JSON.stringify(['Maintenance tonight', 'One more', 'Reacher CM 26.12.2 is out', 'Seen before']), 5000), JSON.stringify(await titles()));
	await closeDialog();
	check('the toggle is off in Settings', (await page.locator('.setting-row', { hasText: 'Show news at start' }).locator('[role="switch"], input[type="checkbox"]').first().evaluate((el) => el.getAttribute('aria-checked') ?? String(el.checked))) === 'false');

	feed = { platform: 'linux', items: [] };
	await show.click();
	check('with no news a notice says so', await until(async () => (await page.locator('text=No news right now.').count()) > 0, 4000));

	// Another dialog (the lock screen, a password or host key prompt) has
	// the keyboard: the popup waits for it to close.
	feed = { platform: 'linux', items: ITEMS };
	await setStored({ showNews: true, newsSeen: [] });
	await start();
	await page.evaluate(() => {
		const d = document.createElement('div');
		d.id = 'other-dialog';
		d.setAttribute('aria-modal', 'true');
		document.body.append(d);
	});
	await until(async () => fetches() === 1, 8000);
	await sleep(1500);
	check('the popup waits while another dialog is open', (await dialog.count()) === 0);
	await page.evaluate(() => document.getElementById('other-dialog')?.remove());
	check('and appears once it closes', await until(async () => (await dialog.count()) === 1, 3000));

	await closeDialog();

	const addDialog = () =>
		page.evaluate(() => {
			const d = document.createElement('div');
			d.id = 'other-dialog';
			d.setAttribute('aria-modal', 'true');
			document.body.append(d);
		});
	const removeDialog = () => page.evaluate(() => document.getElementById('other-dialog')?.remove());
	const openAbout = async () => {
		await page.keyboard.press('Control+,');
		await page.locator('text=About').first().click().catch(() => {});
		await show.waitFor({ timeout: 5000 });
	};

	// Show, then a prompt opens while the file is read: Show waits for it too.
	await openAbout();
	fetchDelay = 1500;
	await show.click();
	await addDialog();
	await sleep(2500);
	check('Show waits for a prompt that opened while reading', (await dialog.count()) === 0);
	await removeDialog();
	check('and shows once it closes', await until(async () => (await dialog.count()) === 1, 3000));
	await closeDialog();
	fetchDelay = 0;

	// The start popup is waiting behind a prompt and news is turned off.
	await setStored({ showNews: true, newsSeen: [] });
	await start();
	await addDialog();
	await until(async () => fetches() === 1, 8000);
	await sleep(800);
	await openAbout();
	await page.locator('.setting-row', { hasText: 'Show news at start' }).locator('[role="switch"], input[type="checkbox"]').first().click();
	check('the toggle turned news off', (await stored('showNews')) === false);
	await removeDialog();
	// Settings is a dialog too: close it, so nothing is in the popup's way.
	await page.keyboard.press('Escape');
	await until(async () => (await page.locator('[aria-modal="true"]').count()) === 0, 3000);
	await sleep(1500);
	check('turning news off cancels the waiting start popup', (await dialog.count()) === 0);
	await openAbout();
	await show.click();
	check('Show still works with news off', await until(async () => (await dialog.count()) === 1, 3000));
	await closeDialog();

	await setStored({ showNews: true, newsSeen: [], locale: 'cs' });
	await start();
	check('Czech picks the translation', await until(async () => (await titles()).includes('Vyšlo Reacher CM 26.12.2'), 8000), JSON.stringify(await titles()));
	await shot('popup-cs');

	const reported = () => calls.filter((c) => c.cmd === 'sync_account_message_seen').map((c) => c.args.id);
	const message = (id, title, extra) => ({ id, organizationName: 'Example Team', title, body: '', persistent: false, createdAt: new Date().toISOString(), seen: false, ...extra });
	messages = [
		message('m1', 'New jump host', { body: 'Use the new jump host from Monday.\n- The old one stops on Friday\n- Ask in the team chat if a session fails' }),
		message('m2', 'Production freeze', { body: 'No changes on production servers this week.', persistent: true }),
		message('m3', 'Seen on the phone', { seen: true })
	];
	await setStored({ showNews: true, newsSeen: ['old-seen', 'today'], locale: 'en' });
	await start();
	await until(async () => (await dialog.count()) === 1, 8000);
	check('organization messages come before the news', JSON.stringify(await titles()) === JSON.stringify(['New jump host', 'Production freeze', 'Reacher CM 26.12.2 is out']), JSON.stringify(await titles()));
	check('with their sender, and the persistent one marked', JSON.stringify((await page.locator('.news .from').allTextContents()).map((s) => s.trim())) === JSON.stringify(['From Example Team', 'From Example Team · shown at every start']), JSON.stringify(await page.locator('.news .from').allTextContents()));
	await closeDialog();
	check('closing reports only the one-time message', await until(() => JSON.stringify(reported()) === JSON.stringify(['m1']), 2000), JSON.stringify(reported()));

	await setStored({ showNews: false });
	await start();
	check('the persistent message is back at the next start, with news off', await until(async () => JSON.stringify(await titles()) === JSON.stringify(['Production freeze']), 8000) && fetches() === 0, JSON.stringify(await titles()));
	check('alone it is titled Messages', (await page.locator('[role="dialog"]').first().textContent()).includes('Messages'));
	await shot('messages');
	await closeDialog();

	// News turned off while the start popup waits: only the news is dropped.
	await setStored({ showNews: true, newsSeen: [] });
	await start();
	await addDialog();
	await until(async () => fetches() === 1, 8000);
	await sleep(800);
	await openAbout();
	await page.locator('.setting-row', { hasText: 'Show news at start' }).locator('[role="switch"], input[type="checkbox"]').first().click();
	await removeDialog();
	await page.keyboard.press('Escape');
	check('turning news off keeps a waiting organization message', await until(async () => JSON.stringify(await titles()) === JSON.stringify(['Production freeze']), 5000), JSON.stringify(await titles()));
	await closeDialog();

	seenFails = true;
	messages = [message('m4', 'Posted while offline')];
	await start();
	await until(async () => (await dialog.count()) === 1, 8000);
	await closeDialog();
	seenFails = false;
	await start();
	await until(() => reported().length > 0, 8000);
	await sleep(1000);
	check('a report that failed is sent at the next start, and the message stays away', JSON.stringify(reported()) === JSON.stringify(['m4']) && (await dialog.count()) === 0, JSON.stringify(reported()));

	await page.keyboard.press('Control+,');
	await page.locator('text=About').first().click().catch(() => {});
	await show.click();
	check('Show asks for seen messages too, the start does not', JSON.stringify(calls.filter((c) => c.cmd === 'sync_account_messages').map((c) => c.args.unseen)) === JSON.stringify([true, false]));
	check('Settings > About > Show lists the messages too', await until(async () => (await titles())[0] === 'Posted while offline' && (await titles()).length > 1, 5000), JSON.stringify(await titles()));
	await closeDialog();

	// The account changes: the app looks again when its window gets focus.
	const switchTo = async (next) => {
		account = next;
		await page.evaluate(() => window.dispatchEvent(new Event('focus')));
	};
	const alex = account;
	const sam = { server: 'https://other.example.com/', username: 'sam', deviceId: 'd2' };
	messages = [message('m5', 'For alex only')];
	await setStored({ showNews: true, newsSeen: ['old-seen', 'today'] });
	await start();
	await until(async () => (await titles()).length === 2, 8000);
	await switchTo(sam);
	check('an open popup loses the old account\'s message and keeps the news', await until(async () => JSON.stringify(await titles()) === JSON.stringify(['Reacher CM 26.12.2 is out']), 3000), JSON.stringify(await titles()));
	await closeDialog();
	check('and nothing is reported for it', reported().length === 0 && !JSON.stringify(await stored('newsSeen')).includes('m5'));

	account = alex;
	await setStored({ showNews: false, newsSeen: [] });
	await start();
	await addDialog();
	await until(() => calls.some((c) => c.cmd === 'sync_account_messages'), 8000);
	await sleep(500);
	await switchTo(null);
	await sleep(300);
	await removeDialog();
	await sleep(1200);
	check('signing out drops a waiting message', (await dialog.count()) === 0 && reported().length === 0);

	account = alex;
	messagesDelay = 1500;
	await start();
	await until(() => calls.some((c) => c.cmd === 'sync_account_messages'), 8000);
	await switchTo(sam);
	await sleep(2500);
	check('an answer for the old account is dropped', (await dialog.count()) === 0);
	messagesDelay = 0;

	// The same message id was shown to alex here, never to sam.
	await setStored({ newsSeen: [`org:${JSON.stringify([alex.server, alex.username, 'm5'])}`] });
	await start();
	check('the next account gets its own message', await until(async () => JSON.stringify(await titles()) === JSON.stringify(['For alex only']), 8000) && reported().length === 0);
	await closeDialog();
	const receipt = calls.find((c) => c.cmd === 'sync_account_message_seen');
	check('and its receipt names that account', JSON.stringify(receipt?.args.account) === JSON.stringify(sam), JSON.stringify(receipt));
} catch (e) {
	failures++;
	console.log(`  FAIL  ${e.message}`);
} finally {
	await browser.close();
	vite.kill();
}

console.log(failures ? `\n${failures} failed` : '\nall passed');
process.exit(failures ? 1 : 0);
