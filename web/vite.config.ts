// The web app (beta): Reacher CM in a browser, served by the Sync server's
// `web` service under /web/. Build with `npm run web:build`; the output goes
// to build/web. See docs/web-app.md.
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig, type Plugin } from 'vite';
import { createHash } from 'crypto';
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
	'security.auto_lock',
	'security.lock_when_hidden'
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

// version.json tells the Sync server's web service and support which build
// is served. Releases attach the build as reachercm-web.tar.gz.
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

// Installable app (PWA): the manifest, its icons, the page's tags for them,
// and the service worker (web/sw.js) that keeps only these files and the
// built assets. See docs/web-app.md.
const ICONS = ['icon-192.png', 'icon-512.png', 'maskable-512.png', 'apple-touch-icon.png'];
function installable(): Plugin {
	return {
		name: 'reachercm-web-installable',
		apply: 'build',
		transformIndexHtml() {
			return [
				{ tag: 'link', attrs: { rel: 'manifest', href: '/web/manifest.json' }, injectTo: 'head' },
				{ tag: 'link', attrs: { rel: 'apple-touch-icon', href: '/web/icons/apple-touch-icon.png' }, injectTo: 'head' }
			];
		},
		generateBundle(_options, bundle) {
			for (const name of ICONS) {
				this.emitFile({ type: 'asset', fileName: `icons/${name}`, source: readFileSync(new URL(`./icons/${name}`, import.meta.url)) });
			}
			const manifest = {
				id: '/web/',
				name: 'Reacher CM',
				short_name: 'Reacher CM',
				description: 'Terminals, remote desktops and files from your Reacher CM vaults.',
				start_url: '/web/',
				scope: '/web/',
				display: 'standalone',
				background_color: '#0e0f12',
				theme_color: '#0e0f12',
				icons: [
					{ src: 'icons/icon-192.png', sizes: '192x192', type: 'image/png', purpose: 'any' },
					{ src: 'icons/icon-512.png', sizes: '512x512', type: 'image/png', purpose: 'any' },
					{ src: 'icons/maskable-512.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' }
				]
			};
			this.emitFile({ type: 'asset', fileName: 'manifest.json', source: JSON.stringify(manifest, null, '\t') + '\n' });
			// The shell: what the first page needs (entry script, its static
			// imports and styles). Everything else is kept when first used.
			const shell = new Set<string>(['manifest.json', ...ICONS.map((n) => `icons/${n}`)]);
			const add = (fileName: string) => {
				const chunk = bundle[fileName];
				if (!chunk || shell.has(fileName)) return;
				shell.add(fileName);
				if (chunk.type !== 'chunk') return;
				chunk.imports.forEach(add);
				chunk.viteMetadata?.importedCss.forEach((css) => shell.add(css));
			};
			for (const chunk of Object.values(bundle)) if (chunk.type === 'chunk' && chunk.isEntry) add(chunk.fileName);
			// A new build is a new worker, which replaces the old copies.
			const build = createHash('sha256')
				.update(pkg.version + '\n' + Object.keys(bundle).sort().join('\n'))
				.digest('hex')
				.slice(0, 16);
			const source = readFileSync(new URL('./sw.js', import.meta.url), 'utf-8')
				.replace("'__BUILD__'", JSON.stringify(build))
				.replace('__SHELL__', JSON.stringify([...shell].sort()));
			this.emitFile({ type: 'asset', fileName: 'sw.js', source });
		}
	};
}

export default defineConfig({
	root: fileURLToPath(new URL('.', import.meta.url)),
	base: '/web/',
	publicDir: false,
	plugins: [webStrings(), svelte(), buildInfo(), installable()],
	define: { APP_VERSION: JSON.stringify(pkg.version) },
	build: {
		outDir: fileURLToPath(new URL('../build/web', import.meta.url)),
		emptyOutDir: true,
		target: 'es2022'
	},
	server: {
		port: 1430,
		proxy: {
			'/api': { target: sync, changeOrigin: true },
			'/oauth': { target: sync, changeOrigin: true }
		}
	}
});
