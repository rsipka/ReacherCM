/**
 * Helpers for the session log viewer: a log saved with "All session output"
 * is the raw byte stream the server sent, escape codes and all, so the
 * viewer replays it through a terminal instead of showing it as text.
 */

/** Base64 (as the backend sends a file) to bytes. */
export function fromBase64(data: string): Uint8Array {
	const bin = atob(data);
	const out = new Uint8Array(bin.length);
	for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
	return out;
}

const ESC = 0x1b;

/**
 * The same bytes without the switches to and from the alternate screen
 * (`ESC[?1049h`, `?1047`, `?47`, also inside a longer list such as
 * `ESC[?1049;1h`), so what a full-screen program drew stays in the
 * scrollback instead of vanishing when it quits.
 */
export function withoutAltScreen(bytes: Uint8Array): Uint8Array {
	const out = new Uint8Array(bytes.length);
	let o = 0;
	let i = 0;
	while (i < bytes.length) {
		if (bytes[i] === ESC && bytes[i + 1] === 0x5b && bytes[i + 2] === 0x3f) {
			// ESC [ ? params h|l
			let j = i + 3;
			while (j < bytes.length && ((bytes[j] >= 0x30 && bytes[j] <= 0x39) || bytes[j] === 0x3b)) j++;
			const final = bytes[j];
			if (j < bytes.length && (final === 0x68 || final === 0x6c)) {
				const params = String.fromCharCode(...bytes.subarray(i + 3, j)).split(';');
				const kept = params.filter((p) => p !== '1049' && p !== '1047' && p !== '47' && p !== '1048');
				if (kept.length !== params.length) {
					if (kept.length && kept.some((p) => p !== '')) {
						const seq = `\x1b[?${kept.join(';')}${String.fromCharCode(final)}`;
						for (let k = 0; k < seq.length; k++) out[o++] = seq.charCodeAt(k);
					}
					i = j + 1;
					continue;
				}
			}
		}
		out[o++] = bytes[i++];
	}
	return out.subarray(0, o);
}

/**
 * A guess at the terminal size the log was written at, which the file does
 * not record: the furthest column and row the server moved the cursor to
 * (`ESC[row;colH`, `ESC[top;bottomr`) and the longest printed line.
 * Zero when nothing says.
 */
export function guessSize(bytes: Uint8Array): { cols: number; rows: number } {
	let cols = 0;
	let rows = 0;
	let line = 0;
	let i = 0;
	const n = bytes.length;
	while (i < n) {
		const b = bytes[i];
		if (b === ESC) {
			if (bytes[i + 1] === 0x5b) {
				let j = i + 2;
				while (j < n && bytes[j] >= 0x20 && bytes[j] <= 0x3f) j++;
				const final = bytes[j];
				const params = String.fromCharCode(...bytes.subarray(i + 2, Math.min(j, i + 40)));
				if (!params.startsWith('?')) {
					const nums = params.split(';').map((p) => parseInt(p, 10));
					if (final === 0x48 || final === 0x66) {
						// CUP / HVP: row;col
						if (nums[0] > 0 && nums[0] < 1000) rows = Math.max(rows, nums[0]);
						if (nums[1] > 0 && nums[1] < 1000) cols = Math.max(cols, nums[1]);
					} else if (final === 0x72) {
						// DECSTBM: top;bottom
						if (nums[1] > 0 && nums[1] < 1000) rows = Math.max(rows, nums[1]);
					} else if (final === 0x47 || final === 0x60) {
						// CHA / HPA: col
						if (nums[0] > 0 && nums[0] < 1000) cols = Math.max(cols, nums[0]);
					}
				}
				i = j + 1;
				continue;
			}
			if (bytes[i + 1] === 0x5d) {
				// OSC: up to BEL or ST
				let j = i + 2;
				while (j < n && bytes[j] !== 0x07 && !(bytes[j] === ESC && bytes[j + 1] === 0x5c)) j++;
				i = bytes[j] === 0x07 ? j + 1 : j + 2;
				continue;
			}
			i += 2;
			continue;
		}
		if (b === 0x0a || b === 0x0d) {
			cols = Math.max(cols, line);
			line = 0;
		} else if (b === 0x08) {
			if (line > 0) line--;
		} else if (b === 0x09) {
			line = (Math.floor(line / 8) + 1) * 8;
		} else if (b >= 0x20 && (b < 0x80 || b >= 0xc0)) {
			// One per character: UTF-8 continuation bytes do not count.
			line++;
		}
		i++;
	}
	cols = Math.max(cols, line);
	return { cols: Math.min(cols, 500), rows: Math.min(rows, 300) };
}

const CONTROL_NAMES: Record<number, string> = { 0x07: '\\a', 0x08: '\\b', 0x09: '\\t', 0x0d: '\\r' };

/** One piece of the raw view: plain text, or a control code made visible. */
export interface RawPart {
	text: string;
	code: boolean;
}

/**
 * The log as text with every control code shown, the way `cat -v` does but
 * readable: ESC as `\e`, CR as `\r`, BEL as `\a`, backspace as `\b`, tab
 * as `\t`, other controls in caret notation (`^X`). Line feeds stay line
 * breaks.
 */
export function rawParts(text: string): RawPart[] {
	const parts: RawPart[] = [];
	let plain = '';
	let code = '';
	const flushPlain = () => {
		if (plain) parts.push({ text: plain, code: false });
		plain = '';
	};
	const flushCode = () => {
		if (code) parts.push({ text: code, code: true });
		code = '';
	};
	for (let i = 0; i < text.length; i++) {
		const c = text.charCodeAt(i);
		if (c === 0x0a) {
			flushCode();
			plain += '\n';
		} else if (c === 0x1b) {
			flushPlain();
			// The escape and what follows it, up to its final character.
			code += '\\e';
			let j = i + 1;
			const next = text[j];
			if (next === '[') {
				code += '[';
				j++;
				while (j < text.length && text.charCodeAt(j) >= 0x20 && text.charCodeAt(j) <= 0x3f) code += text[j++];
				if (j < text.length) code += text[j];
				i = j;
			} else if (next === ']') {
				code += ']';
				j++;
				while (j < text.length && text.charCodeAt(j) !== 0x07 && !(text.charCodeAt(j) === 0x1b && text[j + 1] === '\\')) {
					code += text[j++];
				}
				if (text.charCodeAt(j) === 0x07) code += '\\a';
				else if (j < text.length) {
					code += '\\e\\';
					j++;
				}
				i = j;
			} else if (next === '(' || next === ')') {
				code += next + (text[j + 1] ?? '');
				i = j + 1;
			} else if (next !== undefined) {
				code += next;
				i = j;
			}
		} else if (c < 0x20 || c === 0x7f) {
			flushPlain();
			code += CONTROL_NAMES[c] ?? (c === 0x7f ? '^?' : '^' + String.fromCharCode(0x40 + c));
		} else {
			flushCode();
			plain += text[i];
		}
	}
	flushCode();
	flushPlain();
	return parts;
}

/** The indexes where `query` is found in `text`, case-insensitive unless asked. */
export function findAll(text: string, query: string, caseSensitive = false, limit = 10000): number[] {
	if (!query) return [];
	const hay = caseSensitive ? text : text.toLowerCase();
	const needle = caseSensitive ? query : query.toLowerCase();
	const out: number[] = [];
	let at = hay.indexOf(needle);
	while (at !== -1 && out.length < limit) {
		out.push(at);
		at = hay.indexOf(needle, at + needle.length);
	}
	return out;
}
