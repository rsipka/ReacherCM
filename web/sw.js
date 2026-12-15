// The web app's service worker: keeps the app's own files (its shell) so it
// opens fast and installs like an app. It never touches anything else: the
// Sync API, sign-in, vault downloads and Reacher Link connections are all
// outside its scope or passed straight to the network, so no account or
// vault data is ever stored here. The build fills in BUILD and SHELL.
const BUILD = '__BUILD__';
const SHELL = __SHELL__;
const PREFIX = 'reachercm-shell-';
const CACHE = PREFIX + BUILD;
const SCOPE = new URL(self.registration.scope);
/** The page itself, stored once under the scope's own address. */
const PAGE = SCOPE.href;
const ASSETS = SCOPE.pathname + 'assets/';
const SHELL_PATHS = new Set(SHELL.map((file) => new URL(file, SCOPE).pathname));

self.addEventListener('install', (event) => {
	event.waitUntil(
		(async () => {
			const cache = await caches.open(CACHE);
			// One missing file must not stop the rest (or the update).
			await Promise.all([PAGE, ...SHELL.map((file) => new URL(file, SCOPE).href)].map((url) => keep(cache, url)));
			await self.skipWaiting();
		})()
	);
});

self.addEventListener('activate', (event) => {
	event.waitUntil(
		(async () => {
			for (const name of await caches.keys()) {
				if (name.startsWith(PREFIX) && name !== CACHE) await caches.delete(name);
			}
			await self.clients.claim();
		})()
	);
});

self.addEventListener('fetch', (event) => {
	const request = event.request;
	if (request.method !== 'GET') return;
	const url = new URL(request.url);
	if (url.origin !== SCOPE.origin || !url.pathname.startsWith(SCOPE.pathname)) return;
	if (request.mode === 'navigate') {
		event.respondWith(page(request));
	} else if (!url.search && url.pathname.startsWith(ASSETS)) {
		event.respondWith(asset(request));
	} else if (!url.search && SHELL_PATHS.has(url.pathname)) {
		event.respondWith(fresh(request, request.url));
	}
});

/** Store a shell file if it answers well. */
async function keep(cache, url) {
	try {
		const response = await fetch(url, { cache: 'no-cache' });
		if (usable(response)) await cache.put(url, response);
	} catch {
		/* offline while installing: fetched on use instead */
	}
}

function usable(response) {
	return response.ok && response.type === 'basic' && !response.redirected;
}

/** Every address in the app is the same single page: the network's copy,
 *  else (offline) the stored one. */
async function page(request) {
	try {
		const response = await fetch(request);
		if (usable(response) && (response.headers.get('content-type') ?? '').startsWith('text/html')) {
			const cache = await caches.open(CACHE);
			await cache.put(PAGE, response.clone());
		}
		return response;
	} catch (err) {
		const cached = await caches.match(PAGE);
		if (cached) return cached;
		throw err;
	}
}

/** Built files carry their content's hash in the name, so a stored copy is
 *  always right. */
async function asset(request) {
	const cached = await caches.match(request);
	if (cached) return cached;
	const response = await fetch(request);
	if (usable(response)) {
		const cache = await caches.open(CACHE);
		await cache.put(request, response.clone());
	}
	return response;
}

/** Icons and the manifest: the network's copy, else the stored one. */
async function fresh(request, key) {
	try {
		const response = await fetch(request);
		if (usable(response)) {
			const cache = await caches.open(CACHE);
			await cache.put(key, response.clone());
		}
		return response;
	} catch (err) {
		const cached = await caches.match(key);
		if (cached) return cached;
		throw err;
	}
}
