/**
 * The OpenTofu / Terraform workspace, in a browser page with a stand-in for
 * Tauri: the program menu sets a project to Terraform and the chip names
 * the terraform installed here; the file list opens files in an editor that
 * saves with Ctrl+S, and + adds a file; the Secrets tab fills variables from
 * saved credentials (with a provider's list in one pick) and saves them; the
 * Sync tab shows the vault's view of the files; a project whose folder is
 * not on this computer says so; writing files from settings asks before
 * replacing files a person wrote.
 *
 * Needs Playwright's Chromium; skips cleanly without it. SHOT_DIR=<dir>
 * saves screenshots.
 *
 * Run: node scripts/tofu-workspace-live-test.mjs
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
// MOBILE=1: an iPad (its WebView says Macintosh, and has a touch screen),
// where nothing can be installed and projects run on a server.
const MOBILE = !!process.env.MOBILE;
const ctx = await browser.newContext({
	viewport: MOBILE ? { width: 1180, height: 820 } : { width: 1280, height: 800 },
	colorScheme: 'dark',
	deviceScaleFactor: process.env.SHOT_DIR ? 2 : 1,
	...(MOBILE
		? { hasTouch: true, userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15' }
		: {})
});
const page = await ctx.newPage();
// An iPad reports five touch points; Chromium's touch emulation says one.
if (MOBILE) await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'maxTouchPoints', { get: () => 5 }));
await page.addInitScript(() => {
	localStorage.setItem(
		'reach-settings',
		JSON.stringify({
			setupComplete: true,
			seenFeatures: ['devops', 'containers-k8s'],
			checkForUpdates: false,
			terminalBar: 'hidden',
			serverMonitoring: false,
			theme: 'dark',
			devopsTools: ['tofu']
		})
	);
});

const PROJECT = {
	id: 'p1', name: 'homelab', path: '/home/user/homelab', description: '', createdAt: '', lastOpenedAt: '',
	providers: [], variables: [{ name: 'pm_password', varType: 'string', description: '', defaultValue: null, sensitive: true }],
	environments: [], activeEnvironment: null, resources: [], outputs: [], backend: null, dataSources: [], locals: [], modules: [],
	encryption: null, engine: 'auto', secretEnv: []
};
let project = { ...PROJECT };
const FILES = {
	'main.tf': 'terraform {\n  required_version = ">= 1.6.0"\n}\n',
	'providers.tf': 'provider "proxmox" {\n  endpoint = "https://pve.example.com:8006/"\n}\n',
	'modules/vm/main.tf': 'resource "proxmox_virtual_environment_vm" "this" {}\n',
	'.terraform.lock.hcl': '# lock\n'
};
let dirExists = !MOBILE;
const SESSIONS = [
	{ id: 's1', name: 'build-box', host: 'build.example.com', port: 22, username: 'ops', tags: [], folder_id: null, auth_method: { type: 'Agent' } },
	{ id: 's2', name: 'desktop', host: '10.0.0.5', port: 3389, username: 'me', kind: 'rdp', tags: [], folder_id: null, auth_method: { type: 'Password', password: '' } }
];
const tfBin = { path: '/usr/local/bin/terraform', version: '1.9.5', source: 'path', engine: 'terraform' };
const tofuBin = { path: '/home/user/.local/share/reach/tools/opentofu/1.11.4/tofu', version: '1.11.4', source: 'managed', engine: 'opentofu' };
const binStatus = () => ({
	resolved: project.engine === 'terraform' ? tfBin : tofuBin,
	installed: ['1.11.4'], pinned: null, pinSource: null, pathAvailable: false,
	engine: project.engine, terraform: tfBin, terraformPin: '1.10.0'
});
const syncReport = () => ({
	dir: project.path, dirExists, inVault: true, skipped: [],
	vaultSync: { enabled: true, lastSync: 1764950000000, pending: 0, lastError: null },
	files: [
		{ path: 'main.tf', state: 'same', localChange: null, remoteChange: null, savedAt: '2026-12-05T10:00:00Z', savedFrom: 'laptop' },
		{ path: 'providers.tf', state: 'outgoing', localChange: 'modified', remoteChange: null, savedAt: '2026-12-05T10:00:00Z', savedFrom: 'laptop' },
		{ path: 'modules/vm/main.tf', state: 'incoming', localChange: null, remoteChange: 'added', savedAt: '2026-12-05T11:00:00Z', savedFrom: 'desktop' }
	]
});
const CREDS = [
	{ id: 'cr1', name: 'pve-terraform', username: 'terraform@pve', auth_method: { type: 'Password', password: '••' } },
	{ id: 'cr2', name: 'deploy key', username: 'deploy', auth_method: { type: 'Key', key_id: 'k1' } }
];
const calls = [];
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
		case 'toolchain_check':
			return { installed: true, version: '1.11.4', path: '/x/tofu', warning: null, localUnsupported: false, wsl: false };
		case 'tofu_list_projects':
			return [{ id: 'p1', name: 'homelab', path: PROJECT.path, description: '', createdAt: '', lastOpenedAt: '' }];
		case 'tofu_open_project':
			return project;
		case 'tofu_list_files':
			return dirExists ? Object.keys(FILES).sort() : [];
		case 'tofu_read_file':
			return FILES[args.filename];
		case 'tofu_write_file':
			FILES[args.filename] = args.content;
			return null;
		case 'tofu_binary_status':
			return binStatus();
		case 'tofu_set_engine':
			project = { ...project, engine: args.engine };
			return project;
		case 'tofu_update_secret_env':
			project = { ...project, secretEnv: args.entries };
			return project;
		case 'tofu_sync_status':
			return syncReport();
		case 'tofu_generate_hcl':
			return { files: [{ filename: 'providers.tf', content: '# Written by Reacher CM\n' }] };
		case 'tofu_write_generated_files':
			return args.overwrite ? [] : ['providers.tf'];
		case 'saved_credential_list':
			return CREDS;
		case 'session_list':
			return SESSIONS;
		case 'tofu_set_run_server':
			project = { ...project, runServer: args.server };
			return project;
		case 'devops_server_check':
			return { server: 'build-box', found: [{ program: 'tofu', version: 'OpenTofu v1.11.4' }] };
		case 'devops_device_folder':
			return `/data/app/projects/${args.tool}/${args.projectId}`;
		case 'tofu_set_project_dir':
			project = { ...project, path: args.dir };
			dirExists = true;
			return null;
		case 'tofu_sync_get':
			return 3;
		case 'tofu_run_command':
			return 'run-1';
		case 'session_list_folders':
		case 'vault_list':
		case 'vault_duplicates':
		case 'ssh_list_connections':
		case 'snippet_list':
		case 'theme_list_installed':
		case 'theme_fetch_registry':
		case 'plugin:window|available_monitors':
		case 'password_history_list':
		case 'ssh_algorithm_catalog':
		case 'credential_folder_list':
		case 'ssh_key_list':
		case 'pwmanager_status':
		case 'db_list':
		case 'wireguard_list':
		case 'tofu_get_provider_catalog':
			return [];
		case 'share_load':
		case 'share_get_config':
			return { enabled: false, iceServers: [] };
		case 'mcp_status':
			return { enabled: false, running: false, port: null, shared: [] };
		case 'history_start':
			return { recording: 'commands', paused: false, logFile: null };
		default:
			if (process.env.DEBUG) console.log('  (null for ' + cmd + ')');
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
		// A command's events (a Channel's messages) come back with its
		// result, and are delivered first.
		invoke: async (cmd, args) => {
			const channel = args?.onEvent;
			const plain = channel ? { ...args, onEvent: channel.id } : (args ?? {});
			const r = await window.__bridge({ cmd, args: plain });
			if (r && r.__events) {
				r.__events.forEach((message, index) => callbacks.get(channel.id)?.({ message, index }));
				return r.result;
			}
			return r;
		},
		convertFileSrc: (p) => p
	};
	window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
});

async function shot(name) {
	if (!process.env.SHOT_DIR) return;
	await sleep(400);
	await page.screenshot({ path: `${process.env.SHOT_DIR}/${name}.png` }).catch(() => {});
}
const last = (cmd) => [...calls].reverse().find((c) => c.cmd === cmd);
const ws = () => page.locator('.terminal-wrapper.active .workspace');

try {
	await page.goto(`http://localhost:${port}/`);
	await page.waitForSelector('.tabbar', { timeout: 30000 });
	await until(async () => (await page.locator('.devops-group .row', { hasText: 'OpenTofu' }).count()) > 0);
	check('the tool is listed as OpenTofu / Terraform', (await page.locator('.devops-group .row', { hasText: 'OpenTofu / Terraform' }).count()) > 0);
	const item = page.locator('.devops-group .row.item[data-tool=tofu]', { hasText: 'homelab' });
	if ((await item.count()) === 0) await page.locator('.devops-group .row.tool[data-tool=tofu]').click();
	await until(async () => (await item.count()) === 1);
	await item.click();
	check('the workspace opens', await until(async () => (await ws().count()) === 1));

	if (MOBILE) {
		console.log('\nphone or tablet');
		check('nothing asks to install OpenTofu', !calls.some((c) => c.cmd === 'toolchain_check' && c.args.tool === 'tofu'));
		check('no program menu for this device', (await ws().locator('select.program-select').count()) === 0);
		const runOn = ws().locator('.run-bar select.engine-select');
		const values = await runOn.locator('option').evaluateAll((os) => os.map((o) => o.value));
		check('runs can only go to a server', JSON.stringify(values) === '["server"]', JSON.stringify(values));
		check('the files are not here yet', await until(async () => (await ws().locator('.folder-missing').count()) === 1));
		await shot('mobile-missing');
		await ws().locator('.folder-missing button', { hasText: 'Get the files onto this device' }).click();
		check('they go into the app\'s own storage', await until(async () => last('tofu_set_project_dir')?.args.dir === '/data/app/projects/tofu/p1'));
		check('fetched from the vault', await until(async () => calls.some((c) => c.cmd === 'tofu_sync_get')));
		check('and the banner goes', await until(async () => (await ws().locator('.folder-missing').count()) === 0));
		await ws().locator('.server-gear').click().catch(() => {});
		await runOn.selectOption('server').catch(() => {});
		const dialog = page.locator('.server-form');
		check('choosing the server asks which', await until(async () => (await dialog.count()) === 1));
		await dialog.locator('select.server-session').selectOption('s1');
		await page.locator('.modal-actions button', { hasText: 'Save' }).click();
		check('saved on the project', await until(async () => last('tofu_set_run_server')?.args.server?.sessionId === 's1'));
		await ws().locator('.run-bar button', { hasText: 'Plan' }).click();
		check('Plan runs on the server', await until(async () => last('tofu_run_command')?.args.request.target.type === 'server'));
		await shot('mobile-server');
		throw 'done';
	}

	console.log('\nprogram');
	const engine = ws().locator('select.program-select');
	check('the program menu starts on Automatic', (await engine.inputValue()) === 'auto');
	check('the chip names the app\'s OpenTofu', await until(async () => (await ws().locator('.version-control .chip').innerText()).includes('OpenTofu')));
	await engine.selectOption('terraform');
	check('choosing Terraform is saved on the project', await until(async () => last('tofu_set_engine')?.args.engine === 'terraform'));
	check('the chip names the terraform installed here', await until(async () => /Terraform\s*1\.9\.5/.test(await ws().locator('.version-control .chip').innerText())));
	check('and that .terraform-version asks for another', (await ws().locator('.version-control .chip').innerText()).includes('1.10.0'));
	check('no OpenTofu version menu for Terraform', (await ws().locator('.version-control select').count()) === 1);
	await shot('engine-terraform');

	console.log('\nfiles');
	const fileRows = (await ws().locator('.file-item .file-name').allInnerTexts()).map((x) => x.trim());
	check('subfolders and the lock file are listed', fileRows.includes('modules/vm/main.tf') && fileRows.includes('.terraform.lock.hcl'), JSON.stringify(fileRows));
	await ws().locator('.file-item', { hasText: 'providers.tf' }).click();
	const editor = ws().locator('textarea.file-editor');
	check('a file opens in an editor', await until(async () => (await editor.count()) === 1 && (await editor.inputValue()).includes('proxmox')));
	await editor.fill('provider "proxmox" {\n  endpoint = "https://pve.example.com:8006/"\n  insecure = true\n}\n');
	check('an edit marks the file', (await ws().locator('.file-dirty').count()) === 1);
	await shot('file-editor');
	await editor.press('Control+s');
	check('Ctrl+S saves it', await until(async () => last('tofu_write_file')?.args.content.includes('insecure')));
	check('and the mark goes', await until(async () => (await ws().locator('.file-dirty').count()) === 0));
	await editor.fill('changed');
	await ws().locator('.file-item', { hasText: 'main.tf' }).first().click();
	check('leaving unsaved changes asks first', await until(async () => (await ws().locator('.pending-text').count()) === 1));
	await ws().locator('.file-viewer-header button', { hasText: 'Discard' }).click();
	check('Discard opens the other file', await until(async () => (await editor.inputValue()).includes('required_version')));
	await ws().locator('.add-file-btn').click();
	await ws().locator('.new-file-input').fill('envs/prod.tfvars');
	await ws().locator('.new-file-input').press('Enter');
	check('+ adds a file in a subfolder', await until(async () => last('tofu_write_file')?.args.filename === 'envs/prod.tfvars'));

	console.log('\nsecrets');
	await ws().locator('.tab-bar .tab', { hasText: 'Secrets' }).click();
	await until(async () => (await ws().locator('.secrets-panel').count()) === 1);
	await ws().locator('.secrets-panel select.preset').selectOption({ label: 'Proxmox VE (bpg)' });
	const names = async () => ws().locator('.secrets-panel .row:not(.head) input').evaluateAll((els) => els.map((e) => e.value));
	check('a provider adds its variables', JSON.stringify(await names()) === JSON.stringify(['PROXMOX_VE_USERNAME', 'PROXMOX_VE_PASSWORD']), JSON.stringify(await names()));
	await ws().locator('.secrets-panel button', { hasText: 'Save' }).click();
	check('saving without a credential says what is missing', await until(async () => (await ws().locator('.secrets-panel .error').innerText().catch(() => '')).includes('PROXMOX_VE_USERNAME')));
	const credSelects = ws().locator('.secrets-panel .row:not(.head) select:not(.preset)');
	await credSelects.nth(0).selectOption('cr1');
	await credSelects.nth(2).selectOption('cr1');
	await ws().locator('.secrets-panel button', { hasText: 'Add variable' }).click();
	const third = ws().locator('.secrets-panel .row:not(.head)').nth(2);
	await third.locator('input').fill('TF_VAR_pm_password');
	await third.locator('select').nth(0).selectOption('cr1');
	await shot('secrets');
	await ws().locator('.secrets-panel button', { hasText: 'Save' }).click();
	check('the variables are saved on the project', await until(async () => last('tofu_update_secret_env')?.args.entries?.length === 3));
	const saved = last('tofu_update_secret_env')?.args.entries ?? [];
	check('each with its credential and part', saved[0]?.credentialId === 'cr1' && saved[0]?.part === 'username' && saved[1]?.part === 'password' && saved[2]?.name === 'TF_VAR_pm_password', JSON.stringify(saved));

	console.log('\nsync');
	await ws().locator('.tab-bar .tab', { hasText: 'Sync' }).click();
	check('the Sync tab shows changes on both sides', await until(async () => (await ws().locator('.sync-panel .row').count()) >= 2));
	check('with a badge on the tab', (await ws().locator('.tab-badge').innerText()).trim() === '2');
	await shot('sync');

	console.log('\nwriting files from settings');
	await ws().locator('.tab-bar .tab', { hasText: 'Code' }).click();
	await ws().locator('button', { hasText: 'Generate' }).first().click().catch(() => {});
	const write = page.locator('.modal button', { hasText: /Write/ });
	if (await until(async () => (await write.count()) === 1, 5000)) {
		await write.click();
		check('a file a person wrote is not replaced without asking', await until(async () => (await page.locator('.overwrite-warning.danger').count()) === 1));
		await shot('overwrite-ask');
		await page.locator('.modal button', { hasText: 'Replace them' }).click();
		check('Replace writes anyway', await until(async () => last('tofu_write_generated_files')?.args.overwrite === true));
	} else {
		check('the generate dialog opens', false);
	}

	console.log('\nruns on a server');
	await ws().locator('.tab-bar .tab', { hasText: 'Overview' }).click();
	const runOn = ws().locator('.run-bar select.engine-select');
	await runOn.selectOption('server');
	const dialog = page.locator('.server-form');
	check('choosing Server with none set asks which', await until(async () => (await dialog.count()) === 1));
	check('the run stays on this computer until saved', (await runOn.inputValue()) === 'local');
	const options = (await dialog.locator('select.server-session option').allInnerTexts()).map((x) => x.trim());
	check('only saved SSH sessions are offered', options.some((o) => o.startsWith('build-box')) && !options.some((o) => o.startsWith('desktop')), JSON.stringify(options));
	await dialog.locator('select.server-session').selectOption('s1');
	await dialog.locator('input.server-folder').fill('~/infra/homelab');
	await dialog.locator('button', { hasText: 'Check the server' }).click();
	check('Check says what the server has', await until(async () => (await dialog.locator('.chip.ok', { hasText: 'OpenTofu v1.11.4' }).count()) === 1 && (await dialog.locator('.chip.bad', { hasText: 'terraform' }).count()) === 1));
	await shot('server-dialog');
	await page.locator('.modal-actions button', { hasText: 'Save' }).click();
	check('the server is saved on the project', await until(async () => last('tofu_set_run_server')?.args.server?.sessionId === 's1' && last('tofu_set_run_server')?.args.server?.folder === '~/infra/homelab'));
	check('and runs go there', await until(async () => (await runOn.inputValue()) === 'server'));
	check('the menu names it', (await runOn.locator('option:checked').innerText()).includes('build-box'));
	await ws().locator('.run-bar button', { hasText: 'Plan' }).click();
	check('Plan runs on the server', await until(async () => last('tofu_run_command')?.args.request.target.type === 'server'));
	await shot('server-run-bar');

	console.log('\nfolder not on this computer');
	dirExists = false;
	await ws().locator('.tab-bar .tab', { hasText: 'Sync' }).click();
	await ws().locator('.sync-panel button', { hasText: 'Check again' }).click().catch(() => {});
	await ws().locator('.tab-bar .tab', { hasText: 'Overview' }).click();
	check('a banner says the folder is missing', await until(async () => (await ws().locator('.folder-missing').count()) === 1));
	await shot('folder-missing');
} catch (e) {
	if (e === 'done') {
		// The mobile pass ends here.
	} else {
	failures++;
	console.log('  FAIL  ' + (e?.stack ?? e));
	await page.screenshot({ path: "/tmp/tofu-fail.png" }).catch(() => {});
	}
} finally {
	await browser.close();
	vite.kill();
}

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
process.exit(0);
