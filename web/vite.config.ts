// The web app (beta): Reacher CM in a browser, served by the Sync server's
// `web` service under /web/. Build with `npm run web:build`; the output goes
// to build/web. See docs/web-app.md.
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig, type Plugin } from 'vite';
import { readFileSync } from 'fs';
import { fileURLToPath } from 'url';
import { brand } from '../src/lib/brand';

const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf-8'));
// `npm run web:dev` sends the Sync API to this server (default: a local one).
const sync = process.env.SYNC_URL ?? 'http://127.0.0.1:8080';

// The app's locale files hold every string of the app; the web app ships
// its own, the device approval's, and the app's own labels for what the
// session editor and terminal share with it (so they read the same).
const KEEP = [
	'web.',
	'sync_account.link_',
	'session.',
	'credential.',
	'tabcolor.',
	'cursor.',
	'snippets.',
	'bulk.',
	'folder.',
	'password_history.',
	'termtheme.',
	'logviewer.',
	'termbar.find',
	'terminal.gutter_',
	'history.log_',
	'history.picker_',
	'history.ago_',
	'history.this_session',
	'history.all_sessions',
	'history.no_results',
	'settings.line_numbers',
	'settings.timestamps',
	'settings.gutter_phones',
	'settings.log_',
	'rdp.remote_app_',
	'titlebar.mute',
	'titlebar.unmute',
	'settings.rdp_section',
	'settings.rdp_gfx',
	'split.',
	'broadcast.',
	'files.',
	'explorer.',
	'proxmox.',
	'bmc.',
	's3.',
	'mqtt.',
	'ftp.cert_',
	'ftp.retry',
	'k8s.',
	'logsrc.',
	'logs.',
	'confirm.',
	'env.',
	'help.',
	'status.',
	'time.',
	'nav.kubernetes',
	'db.route_steps',
	'common.'
];
function webStrings(): Plugin {
	return {
		name: 'reachercm-web-strings',
		enforce: 'pre',
		transform(code, id) {
			if (!/[\\/]i18n[\\/]locales[\\/][a-z]+\.json$/.test(id)) return null;
			const all: Record<string, string> = JSON.parse(code);
			const kept = Object.fromEntries(
				Object.entries(all)
					.filter(([key]) => KEEP.some((p) => key.startsWith(p)))
					// The product name, as the app shows it.
					.map(([key, value]) => [key, brand(key, value)])
			);
			return { code: JSON.stringify(kept), map: null };
		}
	};
}

// The app's Proxmox, server management, MQTT and Kubernetes pages run here
// unchanged; the app modules they use are swapped for the web app's (see
// src/desk/).
const desk = (file: string) => fileURLToPath(new URL(`./src/desk/${file}`, import.meta.url));
const APP_MODULES = [
	{ find: /^@tauri-apps\/api\/core$/, replacement: desk('core.ts') },
	{ find: /^@tauri-apps\/plugin-opener$/, replacement: desk('opener.ts') },
	{ find: /^@tauri-apps\/api\/event$/, replacement: desk('event.ts') },
	{ find: /^@tauri-apps\/plugin-clipboard-manager$/, replacement: desk('clipboard.ts') },
	{ find: /^#lib\/state\/navigation\.svelte\.js$/, replacement: desk('navigation.ts') },
	{ find: /^#lib\/state\/ask\.svelte\.js$/, replacement: desk('ask.ts') },
	// The Kubernetes page's own import: clusters are edited in the app.
	{ find: /^\.\/ClusterEditor\.svelte$/, replacement: desk('ClusterEditor.svelte') },
	{ find: /^#lib\/state\/i18n\.svelte\.js$/, replacement: desk('i18n.ts') },
	{ find: /^#lib\/state\/toasts\.svelte\.js$/, replacement: desk('toasts.svelte.ts') },
	{ find: /^#lib\/state\/tabs\.svelte\.js$/, replacement: desk('tabs.ts') },
	{ find: /^#lib\/state\/palette\.svelte\.js$/, replacement: desk('palette.ts') },
	{ find: /^#lib\/state\/wireguard\.svelte\.js$/, replacement: desk('wireguard.ts') },
	{ find: /^#lib\/sessions\/proxmox-console\.js$/, replacement: desk('proxmox-console.ts') },
	{ find: /^#lib\/ipc\/sessions\.js$/, replacement: desk('sessions.ts') },
	{ find: /^#lib\/sessions\/bmc-console\.js$/, replacement: desk('bmc-console.ts') }
];

// version.json tells the Sync server's web service and support which build
// is served. Releases attach the build as reachercm-web.tar.gz.
/**
 * The loading splash's watcher (src/splash.ts) must run even when the app's
 * own scripts fail to download, so it can show an error with Reload. Vite
 * would join every module script of index.html into one bundle, and the
 * page's CSP blocks inline scripts, so it is built as an entry of its own
 * (`build.rollupOptions.input`) and its script tag goes in here, ahead of
 * the app's.
 */
function splashScript(): Plugin {
	return {
		name: 'reacher-splash-script',
		transformIndexHtml: {
			order: 'post',
			handler(_html, ctx) {
				let src = '/web/src/splash.ts';
				if (ctx.bundle) {
					const chunk = Object.values(ctx.bundle).find(
						(c) => c.type === 'chunk' && c.isEntry && c.name === 'splash'
					);
					if (!chunk) throw new Error('splash entry missing from the build');
					src = '/web/' + chunk.fileName;
				}
				return [{ tag: 'script', attrs: { type: 'module', src }, injectTo: 'head-prepend' }];
			}
		}
	};
}

function buildInfo(): Plugin {
	return {
		name: 'reachercm-web-version',
		apply: 'build',
		generateBundle() {
			this.emitFile({
				type: 'asset',
				fileName: 'version.json',
				source: JSON.stringify({ version: pkg.version, commit: process.env.GITHUB_SHA ?? '' }) + '\n'
			});
		}
	};
}

export default defineConfig({
	root: fileURLToPath(new URL('.', import.meta.url)),
	base: '/web/',
	publicDir: false,
	plugins: [webStrings(), svelte(), buildInfo(), splashScript()],
	resolve: { alias: APP_MODULES },
	define: { APP_VERSION: JSON.stringify(pkg.version) },
	build: {
		outDir: fileURLToPath(new URL('../build/web', import.meta.url)),
		emptyOutDir: true,
		target: 'es2022',
		rollupOptions: {
			input: {
				index: fileURLToPath(new URL('index.html', import.meta.url)),
				splash: fileURLToPath(new URL('src/splash.ts', import.meta.url))
			}
		}
	},
	server: {
		port: 1430,
		proxy: {
			'/api': { target: sync, changeOrigin: true },
			'/oauth': { target: sync, changeOrigin: true }
		}
	}
});
