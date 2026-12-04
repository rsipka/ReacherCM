/**
 * Which modifier keys are held right now, for the status bar's key caps.
 *
 * Read from the window's own key events, in the capture phase, so a key
 * held in a terminal, a dialog or a remote desktop canvas counts alike
 * (a canvas that stops the event still lets the capture phase see it).
 * While a remote desktop has native keyboard capture (Windows, macOS) the
 * keys go to it without DOM events: its capture feeds them in by scancode.
 *
 * A phone's or tablet's on-screen keyboard sends no modifier key events, so
 * there the caps show only with a physical keyboard attached.
 *
 * A key released while the window is not focused sends no keyup here, so
 * losing focus clears every key, and any later key or pointer event puts
 * the true state back from its modifier flags.
 */

export type HeldKey = 'ctrl' | 'shift' | 'alt' | 'altgr' | 'meta';

/** The order the caps show in. */
export const HELD_KEY_ORDER: readonly HeldKey[] = ['ctrl', 'shift', 'alt', 'altgr', 'meta'];

const held = $state<Record<HeldKey, boolean>>({ ctrl: false, shift: false, alt: false, altgr: false, meta: false });
/** Keys held through a remote desktop's native capture, by scancode. */
const captured = new Set<string>();

export function heldKeys(): HeldKey[] {
	return HELD_KEY_ORDER.filter((key) => held[key]);
}

function set(key: HeldKey, down: boolean): void {
	if (held[key] !== down) held[key] = down;
}

/** The modifier a KeyboardEvent.key names, if it names one. */
export function modifierOfKey(key: string): HeldKey | null {
	switch (key) {
		case 'Control': return 'ctrl';
		case 'Shift': return 'shift';
		case 'Alt': return 'alt';
		case 'AltGraph': return 'altgr';
		case 'Meta': case 'OS': case 'Super': case 'Hyper': return 'meta';
		default: return null;
	}
}

/** Bring every key in line with an event's modifier flags. AltGr on Windows
 *  arrives as Ctrl+Alt with AltGraph set: shown as AltGr alone. */
function syncFrom(e: KeyboardEvent | MouseEvent): void {
	if (captured.size) return;
	const altgr = typeof e.getModifierState === 'function' && e.getModifierState('AltGraph');
	set('altgr', altgr);
	set('ctrl', e.ctrlKey && !altgr);
	set('alt', e.altKey && !altgr);
	set('shift', e.shiftKey);
	set('meta', e.metaKey);
}

function onKey(e: KeyboardEvent): void {
	syncFrom(e);
	// A modifier's own keydown can come before its flag is set (and its
	// keyup after the flag is still set), depending on the platform.
	const key = modifierOfKey(e.key);
	if (key) set(key, e.type === 'keydown');
}

export function clearHeldKeys(): void {
	captured.clear();
	for (const key of HELD_KEY_ORDER) set(key, false);
}

/** PC set 1 scancodes of the modifiers, as a remote desktop capture sends them. */
export function modifierOfScancode(scancode: number, extended: boolean): HeldKey | null {
	switch (scancode) {
		case 0x1d: return 'ctrl';
		case 0x2a: case 0x36: return 'shift';
		case 0x38: return extended ? 'altgr' : 'alt';
		case 0x5b: case 0x5c: return extended ? 'meta' : null;
		default: return null;
	}
}

/** A key from a remote desktop's native keyboard capture. */
export function noteCapturedKey(scancode: number, extended: boolean, release: boolean): void {
	const key = modifierOfScancode(scancode, extended);
	if (!key) return;
	const id = `${scancode}:${extended}`;
	if (release) captured.delete(id);
	else captured.add(id);
	const still = [...captured].some((other) => {
		const [code, ext] = other.split(':');
		return modifierOfScancode(Number(code), ext === 'true') === key;
	});
	set(key, still);
}

let installed = false;

/** Start listening, once, for the life of the window. */
export function installHeldKeys(): void {
	if (installed || typeof window === 'undefined') return;
	installed = true;
	const opts = { capture: true, passive: true } as const;
	window.addEventListener('keydown', onKey, opts);
	window.addEventListener('keyup', onKey, opts);
	window.addEventListener('pointerdown', syncFrom, opts);
	window.addEventListener('blur', clearHeldKeys);
	document.addEventListener('visibilitychange', () => {
		if (document.hidden) clearHeldKeys();
	});
}
