// Sign-in to the Sync server this page is served from: OAuth with PKCE as
// the `reachercm-web` client, like the desktop app but returning to
// /web/oauth/callback. The server requires two-factor sign-in or a passkey.

import * as store from './store';

const CLIENT_ID = 'reachercm-web';
const SIGN_IN = 'sign-in';
const PENDING = 'reachercm-web-pending';

interface SignIn {
	refresh: string;
	deviceId: string;
	/** Sent with a refresh, kept until it succeeds: a lost answer is then not a replay. */
	retry?: string;
}

interface Tokens {
	access_token: string;
	refresh_token: string;
	device_id: string;
	expires_in: number;
}

export class AuthError extends Error {
	constructor(readonly code: string) {
		super(code);
	}
}

let access: { token: string; until: number } | null = null;

function random(bytes = 32): string {
	return encode(crypto.getRandomValues(new Uint8Array(bytes)));
}

function encode(data: Uint8Array): string {
	return btoa(String.fromCharCode(...data)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/** The Sync server, written as the apps write it (`https://host/`): device approval binds it. */
export function server(): string {
	return `${location.origin}/`;
}

export function callbackUrl(): string {
	return new URL('oauth/callback', `${location.origin}${import.meta.env.BASE_URL}`).href;
}

export function isCallback(): boolean {
	return location.pathname === new URL(callbackUrl()).pathname;
}

function browserLabel(): string {
	const agent = navigator.userAgent;
	const browser = /Edg\//.test(agent)
		? 'Edge'
		: /Firefox\//.test(agent)
			? 'Firefox'
			: /Chrome\//.test(agent)
				? 'Chrome'
				: /Safari\//.test(agent)
					? 'Safari'
					: 'Browser';
	return `${browser} (web)`;
}

/** Go to the server's sign-in page; it comes back to the callback. */
export async function signIn(): Promise<void> {
	const verifier = random();
	const state = random(16);
	const challenge = encode(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier))));
	sessionStorage.setItem(PENDING, JSON.stringify({ verifier, state }));
	const url = new URL('/oauth/authorize', location.origin);
	for (const [key, value] of Object.entries({
		client_id: CLIENT_ID,
		response_type: 'code',
		redirect_uri: callbackUrl(),
		state,
		code_challenge_method: 'S256',
		code_challenge: challenge,
		device_name: browserLabel(),
		platform: 'Web'
	})) {
		url.searchParams.set(key, value);
	}
	location.assign(url.href);
}

async function token(fields: Record<string, string>): Promise<Tokens> {
	let response: Response;
	try {
		response = await fetch('/oauth/token', {
			method: 'POST',
			headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
			body: new URLSearchParams({ client_id: CLIENT_ID, ...fields })
		});
	} catch {
		throw new AuthError('offline');
	}
	if (response.status === 400) {
		const body = await response.json().catch(() => ({}));
		throw new AuthError(body.error === 'invalid_grant' ? 'signed_out' : 'server');
	}
	if (!response.ok) throw new AuthError('server');
	const value = (await response.json()) as Tokens;
	if (!value.access_token || !value.refresh_token) throw new AuthError('server');
	return value;
}

function keep(value: Tokens) {
	access = { token: value.access_token, until: Date.now() + Math.max(30, value.expires_in - 30) * 1000 };
}

/** Finish the sign-in on the callback page. */
export async function finishSignIn(): Promise<void> {
	const params = new URLSearchParams(location.search);
	const pending = JSON.parse(sessionStorage.getItem(PENDING) ?? 'null');
	sessionStorage.removeItem(PENDING);
	history.replaceState(null, '', import.meta.env.BASE_URL);
	if (params.get('error')) throw new AuthError(params.get('error') === 'access_denied' ? 'denied' : 'server');
	if (!pending || params.get('state') !== pending.state || !params.get('code')) throw new AuthError('expired');
	const value = await token({
		grant_type: 'authorization_code',
		code: params.get('code')!,
		redirect_uri: callbackUrl(),
		code_verifier: pending.verifier
	});
	await store.put(SIGN_IN, { refresh: value.refresh_token, deviceId: value.device_id } satisfies SignIn);
	keep(value);
}

export async function signedIn(): Promise<boolean> {
	return (await store.get<SignIn>(SIGN_IN)) !== undefined;
}

let refreshing: Promise<string> | null = null;

async function refresh(): Promise<string> {
	const saved = await store.get<SignIn>(SIGN_IN);
	if (!saved) throw new AuthError('signed_out');
	const retry = saved.retry ?? random();
	if (!saved.retry) await store.put(SIGN_IN, { ...saved, retry });
	try {
		const value = await token({ grant_type: 'refresh_token', refresh_token: saved.refresh, retry_secret: retry });
		await store.put(SIGN_IN, { refresh: value.refresh_token, deviceId: value.device_id } satisfies SignIn);
		keep(value);
		return value.access_token;
	} catch (error) {
		if (error instanceof AuthError && error.code === 'signed_out') await store.remove(SIGN_IN);
		throw error;
	}
}

async function accessToken(): Promise<string> {
	if (access && access.until > Date.now()) return access.token;
	refreshing ??= refresh().finally(() => (refreshing = null));
	return refreshing;
}

/** A Sync API request as this browser's device. */
export async function api(path: string, init: RequestInit = {}): Promise<Response> {
	const send = async (bearer: string) => {
		const headers = new Headers(init.headers);
		headers.set('Authorization', `Bearer ${bearer}`);
		try {
			return await fetch(path, { ...init, headers, cache: 'no-store' });
		} catch {
			throw new AuthError('offline');
		}
	};
	let response = await send(await accessToken());
	if (response.status === 401) {
		access = null;
		response = await send(await accessToken());
	}
	return response;
}

/** Sign out: revoke this browser's device and forget everything it kept. */
export async function signOut(): Promise<void> {
	const saved = await store.get<SignIn>(SIGN_IN);
	access = null;
	if (saved) {
		await fetch('/oauth/revoke', {
			method: 'POST',
			headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
			body: new URLSearchParams({ client_id: CLIENT_ID, token: saved.refresh })
		}).catch(() => undefined);
	}
	await store.clear();
}
