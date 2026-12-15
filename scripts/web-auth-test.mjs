// Two tabs have independent auth modules but share storage and Web Locks.
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

const saved = new Map();
globalThis.testStore = {
	get: async (key) => structuredClone(saved.get(key)),
	put: async (key, value) => saved.set(key, structuredClone(value)),
	remove: async (key) => saved.delete(key),
	clear: async () => saved.clear()
};
registerHooks({
	// Supply the same base path Vite sets on the callback page.
	load(url, context, next) {
		const loaded = next(url, context);
		if (!url.includes('/web/src/lib/auth.ts?')) return loaded;
		return { ...loaded, source: loaded.source.toString().replaceAll('import.meta.env.BASE_URL', "'/web/'") };
	},
	resolve(specifier, context, next) {
		if (specifier === './store') {
			return { shortCircuit: true, url: 'data:text/javascript,export const {get,put,remove,clear}=globalThis.testStore' };
		}
		return next(specifier, context);
	}
});

// Node 22 does not yet have navigator.locks.
const queues = new Map();
Object.defineProperty(navigator, 'locks', {
	value: {
		request(name, run) {
			const result = (queues.get(name) ?? Promise.resolve()).then(() => run());
			queues.set(name, result.catch(() => {}));
			return result;
		}
	}
});

const tab = (id) => import(`../web/src/lib/auth.ts?tab=${id}`);
const [a, b, c, d] = await Promise.all([1, 2, 3, 4].map(tab));
saved.set('sign-in', { refresh: 'first', deviceId: 'browser' });
const requests = [];
let loseReply = false;
let revoked;
globalThis.fetch = async (path, init) => {
	if (path === '/oauth/revoke') revoked = init.body.get('token');
	if (path !== '/oauth/token') return new Response();
	requests.push(Object.fromEntries(init.body));
	if (loseReply) {
		loseReply = false;
		throw new Error('lost response');
	}
	return Response.json({
		device_id: 'browser', access_token: 'access', expires_in: 600,
		refresh_token: 'next-' + requests.length
	});
};

await Promise.all([a.api('/test'), a.api('/test'), b.api('/test')]);
assert.deepEqual(requests.map((r) => r.refresh_token), ['first', 'next-1']);
assert.equal(saved.get('sign-in').refresh, 'next-2');

loseReply = true;
await assert.rejects(c.api('/test'), { code: 'offline' });
assert.ok(requests[2].retry_secret);
await Promise.all([d.api('/test'), c.signOut()]);
assert.deepEqual(requests[3], requests[2], 'another tab recovers the same rotation');
assert.equal(revoked, 'next-4', 'forget waits for the current refresh');
assert.equal(await c.signedIn(), false);

// Forget must win even if the server responds after storage has been cleared.
const callback = await tab(5);
const session = new Map();
globalThis.sessionStorage = {
	setItem: (key, value) => session.set(key, value),
	getItem: (key) => session.get(key),
	removeItem: (key) => session.delete(key)
};
globalThis.history = { replaceState() {} };
globalThis.location = {
	origin: 'https://example.test',
	assign(url) {
		const authorize = new URL(url);
		assert.equal(authorize.pathname, '/oauth/authorize', 'account sign-in uses the Sync login page');
		const state = authorize.searchParams.get('state');
		this.search = '?code=test&state=' + state;
	}
};
const started = Promise.withResolvers();
const reply = Promise.withResolvers();
const revocations = [];
globalThis.fetch = async (path, init) => {
	if (path === '/oauth/token') {
		started.resolve();
		await reply.promise;
		return Response.json({ device_id: 'new', access_token: 'access', expires_in: 600, refresh_token: 'late' });
	}
	assert.equal(path, '/oauth/revoke');
	revocations.push(init.body.get('token'));
	return new Response();
};
saved.set('sign-in', { refresh: 'old', deviceId: 'old' });
await callback.signIn();
const finishing = callback.finishSignIn();
await started.promise;
await c.signOut();
assert.equal(await c.signedIn(), false);
reply.resolve();
await assert.rejects(finishing, { code: 'expired' });
assert.deepEqual(revocations, ['old', 'late']);
assert.equal(await callback.signedIn(), false);
await assert.rejects(callback.api('/test'), { code: 'signed_out' });

// A new sign-in started after forget still works.
await callback.signIn();
await callback.finishSignIn();
assert.equal(await callback.signedIn(), true);
console.log('Browser refresh, retry, callback and forget passed');
