// Remote desktops in the browser: VNC (and RDP) running as WebAssembly over
// the same Link (and SSH) connection as a terminal. The picture is drawn on
// a canvas by DesktopView.svelte; this is what it talks to.

import { WebVnc, type WebTcp } from './ssh';

/** What a protocol tells the page. */
export interface Screen {
	resize(width: number, height: number): void;
	draw(x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray): void;
	/** w 0: no cursor of its own. */
	cursor(w: number, h: number, hotX: number, hotY: number, rgba: Uint8ClampedArray): void;
	clipboard(text: string): void;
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
	ctrlAltDel(): void;
	close(): void;
}

/** A failed login, with what to ask for. */
export class DesktopLoginError extends Error {
	constructor(
		readonly reason: 'wrong_password' | 'needs_password',
		message: string
	) {
		super(message);
	}
}

const XK_CONTROL_L = 0xffe3;
const XK_ALT_L = 0xffe9;
const XK_DELETE = 0xffff;

/** VNC over `tcp` (used up). */
export async function startVnc(
	tcp: WebTcp,
	login: { username: string; password: string; privatePath: boolean },
	screen: Screen,
	keysym: (e: KeyboardEvent) => number | null
): Promise<Remote> {
	let vnc: WebVnc;
	try {
		vnc = (await WebVnc.start(
			tcp,
			login.username,
			login.password,
			login.privatePath,
			(w: number, h: number) => screen.resize(w, h),
			(x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray) => screen.draw(x, y, w, h, rgba),
			(w: number, h: number, hx: number, hy: number, rgba: Uint8ClampedArray) => screen.cursor(w, h, hx, hy, rgba),
			(text: string) => screen.clipboard(text),
			(error: string | null) => screen.closed(error)
		)) as WebVnc;
	} catch (e) {
		const message = e instanceof Error ? e.message : String(e);
		if (message === 'vnc_wrong_password') {
			throw new DesktopLoginError(login.password ? 'wrong_password' : 'needs_password', message);
		}
		if (message === 'vnc_needs_password') throw new DesktopLoginError('needs_password', message);
		throw e;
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
