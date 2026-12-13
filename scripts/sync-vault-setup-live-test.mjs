/**
 * Joining or starting Sync vaults from the start screen and the setup
 * wizard, in a browser page with a stand-in for Tauri.
 *
 * What it proves:
 *   - Signed in to Sync with no local vault yet, the start screen offers
 *     "Join your synced vaults" and "Start a new personal vault" (no
 *     local-only Initialize), and Create vault makes the identity and moves
 *     it to Sync.
 *   - When the account already has a personal vault, creating is not
 *     offered; Request access starts a request, its QR names the server
 *     and account, and an unclaimed request that expires is renewed.
 *   - Signed out, the start screen offers to sign in to Sync first.
 *   - The setup wizard's Account Sync step shows the same choices.
 *
 * Needs Playwright's Chromium; skips cleanly without it. Starts `vite dev`
 * on a free port. SHOT_DIR=<folder> saves screenshots.
 *
 * Run: node scripts/sync-vault-setup-live-test.mjs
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



const ACCOUNT = { server: 'https://sync.example.com/', username: 'alex', deviceId: 'device-1' };
const ID1 = 'A'.repeat(43);
const ID2 = 'B'.repeat(43);
const browser = await chromium.launch({ args: ['--disable-webgl', '--disable-3d-apis'] });

async function open({ signedIn = true, remotePersonal = false, setup = false, width = 1200, identity = false, synced = false, pending = [] } = {}) {
	const page = await browser.newPage({ viewport: { width, height: 760 }, deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1 });
	const state = { identity, calls: [], starts: 0, expireFirst: true, polls: 0 };
	page.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
	await page.addInitScript((setup) => {
		localStorage.setItem('reach-settings', JSON.stringify({ setupComplete: !setup, seenFeatures: [], checkForUpdates: false, terminalBar: 'hidden', serverMonitoring: false }));
	}, setup);
	await page.exposeBinding('__bridge', async (_src, { cmd, args }) => {
		state.calls.push({ cmd, args });
		switch (cmd) {
			case 'plugin:event|listen':
				return args.handler;
			case 'vault_has_identity':
				return state.identity;
			case 'credential_has_master_password':
			case 'vault_auto_unlock':
				return true;
			case 'vault_is_locked':
			case 'vault_is_held':
				return false;
			case 'vault_init_identity':
				state.identity = true;
				return 'uuid-1';
			case 'sync_account_status':
				return signedIn ? ACCOUNT : null;
			case 'vault_account_has_personal':
				return remotePersonal;
			case 'vault_account_sync_enabled':
				return synced || state.calls.some((c) => c.cmd === 'vault_enable_account_sync');
			case 'vault_enable_account_sync':
				return 'vault-1';
			case 'sync_vault_enrollment_start':
				state.starts++;
				return state.starts === 1 ? ID1 : ID2;
			case 'sync_vault_enrollment_status':
				if (args.id === ID1 && state.expireFirst && !args.approve) {
					await new Promise((r) => setTimeout(r, 1200));
					throw 'sync_account.link_expired';
				}
				// The other device picks the renewed request up after a few polls.
				if (args.approve || ++state.polls > 3) return { code: '482913', ready: false };
				return { code: null, ready: false };
			case 'sync_vault_enrollment_pending':
				return pending;
			case 'sync_vault_enrollment_claim':
				return null;
			case 'qr_svg':
				return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/><rect x="2" y="2" width="6" height="6" fill="#fff"/></svg>';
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
	
	await page.goto(`http://localhost:${port}/`);
	return { page, state };
}
async function shot(page, name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(400);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}

try {
	console.log('\nstart screen, new account');
	{
		const { page, state } = await open({ remotePersonal: false });
		const setup = page.locator('.init-section .vault-setup');
		check('vault choices show', await until(async () => (await setup.isVisible()) && (await setup.innerText()).includes('Join your synced vaults')));
		check('creating is offered', await until(() => page.getByRole('button', { name: 'Create vault' }).isVisible()));
		check('no local-only Initialize while signed in', !(await page.locator('.init-btn').isVisible()));
		await shot(page, 'start-new-account');
		await page.getByRole('button', { name: 'Create vault' }).click();
		check('identity made then moved to Sync', await until(() => state.calls.some((c) => c.cmd === 'vault_enable_account_sync'))
			&& state.calls.findIndex((c) => c.cmd === 'vault_init_identity') < state.calls.findIndex((c) => c.cmd === 'vault_enable_account_sync'));
		await page.close();
	}

	console.log('\nstart screen, account with a vault');
	{
		const { page, state } = await open({ remotePersonal: true });
		check('creating explains the existing vault', await until(() => page.getByText('This account already has a personal vault').isVisible()));
		check('no Create vault button', !(await page.getByRole('button', { name: 'Create vault' }).isVisible()));
		await shot(page, 'start-existing-vault');
		await page.locator('.vault-setup').getByRole('button', { name: 'Request access' }).click();
		check('a request starts', await until(() => state.starts === 1));
		check('QR shows without a click', await until(() => page.locator('.waiting .qr svg').isVisible()));
		check('steps say what to do', await page.getByText('Approve this device').isVisible()
			&& await page.getByText('Settings > Sync > Scan an approval QR').isVisible());
		check('renewal countdown shows', await until(() => page.getByText(/New QR code in [45]:\d\d/).isVisible()));
		await shot(page, 'join-waiting');
		check('QR names server and account', await until(() => state.calls.some((c) => c.cmd === 'qr_svg'
			&& c.args.text === `reachercm-vault-approve2:${ID1}?s=https%3A%2F%2Fsync.example.com%2F&u=alex`)));
		check('an expired request is renewed', await until(() => state.starts === 2, 8000));
		check('with a new QR', await until(() => state.calls.some((c) => c.cmd === 'qr_svg' && c.args.text.includes(ID2))));
		check('no expired message', !(await page.getByText('canceled or expired').isVisible()));
		check('the comparison code replaces the QR', await until(() => page.locator('.waiting .verification').isVisible(), 10000)
			&& (await page.locator('.waiting .verification').innerText()) === '482913'
			&& !(await page.locator('.waiting .qr').isVisible()));
		await shot(page, 'join-code');
		await page.close();
	}

	console.log('\nstart screen, signed out');
	{
		const { page } = await open({ signedIn: false });
		check('sign in offered', await until(() => page.getByRole('button', { name: 'Sign in to Sync' }).isVisible()));
		check('Initialize still there', await page.locator('.init-btn').isVisible());
		await shot(page, 'start-signed-out');
		await page.close();
	}

	const settings = (page, target) => page.evaluate(async (target) => (await import('/src/lib/state/shortcuts.svelte.ts')).openSettings(target), target);

	console.log('\nSettings > Sync on a device that syncs');
	{
		const { page } = await open({ identity: true, synced: true, remotePersonal: true });
		await page.waitForSelector('.tabbar', { timeout: 30000 });
		await sleep(500);
		await settings(page, 'sync');
		check('vaults card says it syncs', await until(() => page.getByText('Your personal vault syncs through Reacher CM Sync.').first().isVisible()));
		check('no "Join your synced vaults" there', !(await page.locator('.modal, [role=dialog]').getByText('Join your synced vaults').count()));
		check('approvals card says nothing is waiting', await page.getByText('No requests from other devices right now.').isVisible());
		await shot(page, 'settings-synced');
		await page.close();
	}

	console.log('\nreviewing a request from its notice');
	{
		const { page, state } = await open({ identity: true, synced: true, remotePersonal: true, pending: [{ id: ID1, label: 'Pixel 9', platform: 'Android' }] });
		const review = page.getByRole('button', { name: 'Review' }).first();
		check('a notice offers Review', await until(() => review.isVisible()));
		await review.click();
		check('Review claims that request', await until(() => state.calls.some((c) => c.cmd === 'sync_vault_enrollment_claim' && c.args.id === ID1)));
		check('it asks to approve the device by name', await until(() => page.getByText('Approve Pixel 9?').isVisible()));
		check('with the code', await until(() => page.locator('.review .verification').isVisible()));
		check('Deny is offered', await page.getByRole('button', { name: 'Deny' }).isVisible());
		await shot(page, 'approve-review');
		await page.close();
	}

	console.log('\nsetup wizard');
	{
		const { page } = await open({ remotePersonal: false, setup: true });
		await page.waitForSelector('.welcome-overlay', { timeout: 30000 });
		let found = false;
		for (let i = 0; i < 8 && !found; i++) {
			found = await page.getByText('Account Sync').isVisible();
			if (!found) {
				await page.locator('.welcome-overlay').getByRole('button', { name: /^(Next|Continue|Get started|Skip)$/ }).last().click().catch(() => {});
				await sleep(300);
			}
		}
		check('account step reached', found);
		check('setup shows the vault choices', await until(() => page.locator('.welcome-overlay .vault-setup').isVisible()));
		check('setup offers to create', await page.locator('.welcome-overlay').getByRole('button', { name: 'Create vault' }).isVisible());
		await shot(page, 'setup-account-step');
		await page.close();
	}
} finally {
	await browser.close();
	vite.kill();
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nAll passed');
process.exit(0);
