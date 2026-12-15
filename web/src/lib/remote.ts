// Remote desktops in the browser: VNC (and RDP) running as WebAssembly over
// the same Link (and SSH) connection as a terminal. The picture is drawn on
// a canvas by DesktopView.svelte; this is what it talks to.

import { SCANCODES } from '#lib/data/rdp-scancodes.js';
import { RdpStart, VncStart, WebRdp, WebVnc, type WebTcp } from './ssh';
import type { H264 } from './h264';
import type { SoundMessage } from './rdp-sound';

/** A RemoteApp window, as the app's window row shows it. */
export interface RailWindow {
	id: number;
	title: string;
	state: 'normal' | 'minimized' | 'maximized';
	listed: boolean;
	active: boolean;
}

/** What a protocol tells the page. */
export interface Screen {
	resize(width: number, height: number): void;
	draw(x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray): void;
	/** w 0: no cursor; w -1: the system's arrow. */
	cursor(w: number, h: number, hotX: number, hotY: number, rgba: Uint8ClampedArray): void;
	clipboard(text: string): void;
	/** A picture the remote copied (PNG). */
	clipboardPicture?(png: Uint8Array): void;
	/** Remote sound. */
	sound?(message: SoundMessage): void;
	/** A RemoteApp's windows changed. */
	windows?(list: RailWindow[]): void;
	/** Something to tell (a RemoteApp that did not start). */
	notice?(message: string): void;
	/** The connection ended: an error, or null when it simply closed. */
	closed(error: string | null): void;
}

/** What the page sends. */
export interface Remote {
	/** Ask for changes; called on each animation frame while showing. */
	refresh(): void;
	keyDown(e: KeyboardEvent): void;
	keyUp(e: KeyboardEvent): void;
	/** Every held key up (the page lost focus). */
	releaseAll(): void;
	/** Pointer at remote x, y with buttons (bit 0 left, 1 middle, 2 right). */
	pointer(x: number, y: number, buttons: number): void;
	/** A wheel notch at x, y: up or down. */
	wheel(x: number, y: number, buttons: number, up: boolean): void;
	clipboard(text: string): void;
	/** A local picture (PNG) for the remote clipboard. */
	clipboardPicture?(png: Uint8Array): void;
	/** A RemoteApp window's command. */
	windowCommand?(id: number, command: 'activate' | 'minimize' | 'maximize' | 'restore' | 'close'): void;
	ctrlAltDel(): void;
	/** The view is now this size (CSS pixels): the desktop may follow. */
	fit?(width: number, height: number): void;
	close(): void;
}

/** A failed login, with what to ask for. */
export class DesktopLoginError extends Error {
	constructor(
		readonly reason: 'wrong_password' | 'needs_password' | 'needs_username',
		message: string
	) {
		super(message);
	}
}

const XK_CONTROL_L = 0xffe3;
const XK_ALT_L = 0xffe9;
const XK_DELETE = 0xffff;

/**
 * VNC with encryption, first step over `tcp` (used up): `vencrypt` (TLS
 * inside RFB) or `tls` (from the first byte). The result's `certificate()`
 * is for the page to check before `startVnc` logs in.
 */
export async function beginVnc(tcp: WebTcp, encryption: 'vencrypt' | 'tls', host: string, hasUsername: boolean, stop?: Promise<string>): Promise<VncStart> {
	try {
		return (await WebVnc.begin(tcp, encryption, host, hasUsername, stop)) as VncStart;
	} catch (e) {
		throw loginError(e, '', 'vnc');
	}
}

/** VNC over `conn` (used up): a plain connection, or an encrypted one from `beginVnc`. */
export async function startVnc(
	conn: WebTcp | VncStart,
	login: { username: string; password: string; privatePath: boolean },
	screen: Screen,
	keysym: (e: KeyboardEvent) => number | null,
	stop?: Promise<string>
): Promise<Remote> {
	let vnc: WebVnc;
	const callbacks = [
		(w: number, h: number) => screen.resize(w, h),
		(x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray) => screen.draw(x, y, w, h, rgba),
		(w: number, h: number, hx: number, hy: number, rgba: Uint8ClampedArray) => screen.cursor(w, h, hx, hy, rgba),
		(text: string) => screen.clipboard(text),
		(error: string | null) => screen.closed(error)
	] as const;
	try {
		vnc = (
			conn instanceof VncStart
				? await conn.finish(login.username, login.password, login.privatePath, ...callbacks, stop)
				: await WebVnc.start(conn, login.username, login.password, login.privatePath, ...callbacks, stop)
		) as WebVnc;
	} catch (e) {
		throw loginError(e, login.password, 'vnc');
	} finally {
		if (conn instanceof VncStart) conn.free();
	}
	// The keysym each held key went down as, so it comes up as the same one
	// even if Shift was let go in between.
	const held = new Map<string, number>();
	return {
		refresh: () => vnc.refresh(),
		keyDown(e) {
			const sym = held.get(e.code) ?? keysym(e);
			if (sym === null) return;
			held.set(e.code, sym);
			vnc.key(sym, true);
		},
		keyUp(e) {
			const sym = held.get(e.code) ?? keysym(e);
			held.delete(e.code);
			if (sym !== null) vnc.key(sym, false);
		},
		releaseAll() {
			for (const sym of held.values()) vnc.key(sym, false);
			held.clear();
		},
		pointer: (x, y, buttons) => vnc.pointer(x, y, buttons),
		wheel(x, y, buttons, up) {
			const bit = up ? 1 << 3 : 1 << 4;
			vnc.pointer(x, y, buttons | bit);
			vnc.pointer(x, y, buttons);
		},
		clipboard: (text) => vnc.clipboard(text),
		ctrlAltDel() {
			for (const sym of [XK_CONTROL_L, XK_ALT_L, XK_DELETE]) vnc.key(sym, true);
			for (const sym of [XK_DELETE, XK_ALT_L, XK_CONTROL_L]) vnc.key(sym, false);
		},
		close() {
			vnc.close();
			vnc.free();
		}
	};
}

/** A connect or login error from the protocol, as the page tells it. */
function loginError(e: unknown, password: string, prefix: 'vnc' | 'rdp'): unknown {
	const message = e instanceof Error ? e.message : String(e);
	if (message === `${prefix}_wrong_password`) {
		return new DesktopLoginError(password ? 'wrong_password' : 'needs_password', message);
	}
	if (message === `${prefix}_needs_password`) return new DesktopLoginError('needs_password', message);
	if (message === `${prefix}_needs_username`) return new DesktopLoginError('needs_username', message);
	return e;
}

/**
 * RDP, first step over `tcp` (used up): negotiate and run TLS. The result's
 * `certificate()` is for the page to check before `startRdp` logs in.
 */
export async function beginRdp(
	tcp: WebTcp,
	host: string,
	login: { username: string; password: string; domain: string },
	width: number,
	height: number,
	options: Record<string, unknown> | undefined,
	stop?: Promise<string>,
	display: RdpDisplay = { gfx: false, thinClient: false, h264: null }
): Promise<RdpStart> {
	try {
		return (await WebRdp.begin(tcp, host, login.username, login.password, login.domain, width, height, options ? JSON.stringify(options) : '', stop, display)) as RdpStart;
	} catch (e) {
		throw loginError(e, login.password, 'rdp');
	}
}

/** How the picture comes: the graphics pipeline (the app's setting), as a
 *  thin client (older picture formats only), with the browser's H.264. */
export interface RdpDisplay {
	gfx: boolean;
	thinClient: boolean;
	h264: H264 | null;
}

/** How the session's own settings shape an RDP tab. */
export interface RdpLook {
	/** A fixed desktop size: it does not follow the tab. */
	fixed: boolean;
	/** Copy and paste between here and the desktop (the session's Clipboard). */
	clipboard: boolean;
}

/** RDP, second step: log in and show the desktop. */
export async function startRdp(
	start: RdpStart,
	password: string,
	screen: Screen,
	look: RdpLook = { fixed: false, clipboard: true },
	stop?: Promise<string>
): Promise<Remote> {
	let rdp: WebRdp;
	try {
		rdp = (await start.finish(
			(w: number, h: number) => screen.resize(w, h),
			(x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray) => screen.draw(x, y, w, h, rgba),
			(w: number, h: number, hx: number, hy: number, rgba: Uint8ClampedArray) => screen.cursor(w, h, hx, hy, rgba),
			(value: string | Uint8Array) => {
				if (!look.clipboard) return;
				if (typeof value === 'string') screen.clipboard(value);
				else screen.clipboardPicture?.(value);
			},
			(kind: string, value: unknown) => {
				if (kind === 'sound') screen.sound?.(value as SoundMessage);
				else if (kind === 'windows') screen.windows?.(JSON.parse(value as string) as RailWindow[]);
				else if (kind === 'remote_app_error') screen.notice?.(value as string);
			},
			(error: string | null) => screen.closed(error),
			stop
		)) as WebRdp;
	} catch (e) {
		throw loginError(e, password, 'rdp');
	} finally {
		start.free();
	}
	let buttons = 0;
	let locks = '';
	let fitTimer: ReturnType<typeof setTimeout> | undefined;
	const key = (e: KeyboardEvent, down: boolean) => {
		const entry = SCANCODES[e.code];
		if (entry) {
			rdp.key(entry[0], entry[1], down);
		} else if (down && e.key.length === 1) {
			// A key the table does not know (or a phone keyboard): its text.
			rdp.unicode(e.key);
		}
	};
	return {
		refresh() {},
		keyDown(e) {
			// The remote's Caps, Num and Scroll Lock follow the local ones.
			const now = ['CapsLock', 'NumLock', 'ScrollLock'].map((k) => (e.getModifierState(k) ? '1' : '0')).join('');
			if (now !== locks && !['CapsLock', 'NumLock', 'ScrollLock'].includes(e.code)) {
				locks = now;
				rdp.syncLocks(now[0] === '1', now[1] === '1', now[2] === '1');
			}
			key(e, true);
		},
		keyUp: (e) => key(e, false),
		releaseAll() {
			rdp.releaseAll();
			buttons = 0;
		},
		pointer(x, y, next) {
			const changed = buttons ^ next;
			if (!changed) {
				rdp.pointerMove(x, y);
				return;
			}
			for (const b of [0, 1, 2]) {
				if (changed & (1 << b)) rdp.pointerButton(x, y, b, (next & (1 << b)) !== 0);
			}
			buttons = next;
		},
		wheel(x, y, _buttons, up) {
			rdp.pointerMove(x, y);
			rdp.wheel(true, up ? 120 : -120);
		},
		clipboard: (text) => look.clipboard && rdp.clipboard(text),
		clipboardPicture: (png) => look.clipboard && rdp.clipboardPicture(png),
		windowCommand: (id, command) => rdp.windowCommand(id, command),
		ctrlAltDel() {
			const keys: [number, boolean][] = [SCANCODES.ControlLeft, SCANCODES.AltLeft, SCANCODES.Delete];
			for (const [code, ext] of keys) rdp.key(code, ext, true);
			for (const [code, ext] of [...keys].reverse()) rdp.key(code, ext, false);
		},
		fit: look.fixed
			? undefined
			: (width, height) => {
					clearTimeout(fitTimer);
					// Only once the person stops dragging the window.
					fitTimer = setTimeout(() => rdp.resize(Math.round(width), Math.round(height)), 500);
				},
		close() {
			clearTimeout(fitTimer);
			rdp.close();
			rdp.free();
		}
	};
}

export { fixedSize } from './rdp-size';
