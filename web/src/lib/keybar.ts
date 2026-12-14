// The phone key row's keys as the bytes a real keyboard sends, the same as
// the app's terminal (Esc, Tab, arrows, PgUp/PgDn, F-keys, symbols), with
// Ctrl and Alt held for the next key, typed or tapped.

export interface Held {
	ctrl: boolean;
	alt: boolean;
}

/** Typed text with the held Ctrl/Alt applied (Ctrl+C is ^C, Alt adds ESC). */
export function withModifiers(data: string, held: Held): string {
	if (!held.ctrl && !held.alt) return data;
	let out = data;
	if (held.ctrl && data.length === 1) {
		const c = data.toLowerCase().charCodeAt(0);
		if (c >= 97 && c <= 122) out = String.fromCharCode(c - 96);
		else if (data === ' ' || data === '@') out = '\x00';
		else if ('[\\]^_'.includes(data)) out = String.fromCharCode(data.charCodeAt(0) & 0x1f);
		else if (data === '?') out = '\x7f';
	}
	if (held.alt) out = '\x1b' + out;
	return out;
}

/** What a key of the row sends, or null for none (Ctrl, Alt: held instead). */
export function keySequence(id: string, held: Held, appCursor: boolean): string | null {
	// xterm's modifier parameter: 3 is Alt, 5 is Ctrl, 7 is both.
	const mod = (held.alt ? 2 : 0) + (held.ctrl ? 4 : 0);
	const cursor = (letter: string) => (mod ? `\x1b[1;${mod + 1}${letter}` : appCursor ? `\x1bO${letter}` : `\x1b[${letter}`);
	const tilde = (n: number) => (mod ? `\x1b[${n};${mod + 1}~` : `\x1b[${n}~`);
	if (id.startsWith('sym:')) return withModifiers(id.slice(4), held);
	const fn = /^f(\d{1,2})$/.exec(id);
	if (fn) {
		// F1-F4 are SS3 P-S; F5 and up CSI n ~ with xterm's numbers (no 16, 22).
		const n = Number(fn[1]);
		if (n < 1 || n > 12) return null;
		return n <= 4 ? (mod ? `\x1b[1;${mod + 1}${'PQRS'[n - 1]}` : `\x1bO${'PQRS'[n - 1]}`) : tilde([15, 17, 18, 19, 20, 21, 23, 24][n - 5]);
	}
	switch (id) {
		case 'esc':
			return '\x1b';
		case 'tab':
			return held.alt ? '\x1b\t' : '\t';
		case 'up':
			return cursor('A');
		case 'down':
			return cursor('B');
		case 'right':
			return cursor('C');
		case 'left':
			return cursor('D');
		case 'home':
			return cursor('H');
		case 'end':
			return cursor('F');
		case 'pgup':
			return tilde(5);
		case 'pgdn':
			return tilde(6);
		case 'del':
			return tilde(3);
		default:
			return null;
	}
}
