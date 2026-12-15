// Session logging in the browser, as the app's Settings > Terminal >
// Session logging does it (src-tauri/src/ssh/session_log.rs, after PuTTY):
// "Printable output" keeps printed text plus CR, LF and tab; "All session
// output" keeps every byte the server sent. A page cannot write to a
// folder, so the log is kept in the tab's memory and saved as a download
// (named with the same `&` placeholders) or opened in the log viewer.
// Only output is logged, never keystrokes.

export type LogKind = 'printable' | 'all';
export type LogState = 'on' | 'paused' | 'stopped';

/** The most a tab keeps; past it the log stops (and says so in the file). */
export const LOG_LIMIT = 64 * 1024 * 1024;

/**
 * How many rows a replay terminal keeps, so a long log can't make it hold
 * more cells than this (xterm keeps 12 bytes a cell, so about 150 MB);
 * the oldest rows go first, as in a terminal.
 */
export const REPLAY_CELLS = 12_000_000;

export function replayRows(cols: number): number {
	return Math.max(1000, Math.min(200_000, Math.floor(REPLAY_CELLS / Math.max(1, cols))));
}

export const DEFAULT_LOG_NAME = '&S-&H-&Y&M&D-&T.log';

const pad = (n: number) => String(n).padStart(2, '0');

function stamp(now: Date): string {
	return `${now.getFullYear()}.${pad(now.getMonth() + 1)}.${pad(now.getDate())} ${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
}

/** PuTTY's header line, with Reacher CM in place of PuTTY. */
export function headerLine(now: Date): string {
	return `=~=~=~=~=~=~=~=~=~=~=~= Reacher CM log ${stamp(now)} =~=~=~=~=~=~=~=~=~=~=~=\r\n`;
}

function marker(what: string, now: Date): string {
	return `\r\n=~=~=~=~=~=~=~=~=~=~=~= Reacher CM log ${what} ${stamp(now)} =~=~=~=~=~=~=~=~=~=~=~=\r\n`;
}

/** Characters a file name may not have (Windows' set, everywhere) and controls. */
function sanitise(text: string): string {
	return text.replace(/[<>:"/\\|?*\u0000-\u001f\u007f-\u009f]/g, '.');
}

/**
 * PuTTY's `xlatlognam`, as the app expands it: `&Y &M &D &T &H &P &S &&`.
 * `&S` with no session name (or the host again) inserts nothing and takes
 * one `-`, `_` or space after it along. A path in the name keeps only its
 * last part, as a download cannot go to a folder.
 */
export function expandLogName(pattern: string, session: string, host: string, port: number, now: Date): string {
	const name = pattern.trim() || DEFAULT_LOG_NAME;
	const s = session.trim();
	const noSession = !s || s.toLowerCase() === host.trim().toLowerCase();
	let out = '';
	for (let i = 0; i < name.length; i++) {
		const c = name[i];
		if (c !== '&') {
			out += c;
			continue;
		}
		const k = name[++i];
		if (k === undefined) break;
		let inserted: string;
		switch (k.toLowerCase()) {
			case 'y': inserted = String(now.getFullYear()); break;
			case 'm': inserted = pad(now.getMonth() + 1); break;
			case 'd': inserted = pad(now.getDate()); break;
			case 't': inserted = `${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`; break;
			case 'h': inserted = host; break;
			case 'p': inserted = String(port); break;
			case 's':
				if (noSession) {
					if ('-_ '.includes(name[i + 1] ?? 'x')) i++;
					continue;
				}
				inserted = s;
				break;
			case '&': inserted = '&'; break;
			default: inserted = `&${k}`;
		}
		out += sanitise(inserted);
	}
	const last = out.split(/[\\/]/).filter(Boolean).pop() ?? '';
	return last && last !== '.' && last !== '..' ? last : 'session.log';
}

/**
 * Drops control sequences from terminal output, keeping printed text, CR,
 * LF and tab, like the DEC VT parser the app uses: ESC sequences, CSI,
 * OSC/DCS/SOS/PM/APC strings (to BEL or ST) and other C0/C1 controls go.
 * State is kept, so a sequence split across two chunks is still dropped.
 */
export class Printable {
	private state: 'text' | 'esc' | 'csi' | 'string' | 'string-esc' | 'esc-inter' = 'text';
	private oscLike = false;

	push(text: string): string {
		let out = '';
		for (const ch of text) {
			const code = ch.codePointAt(0)!;
			switch (this.state) {
				case 'text':
					if (code === 0x1b) this.state = 'esc';
					else if (code === 0x9b) this.state = 'csi';
					else if (code === 0x9d || code === 0x90 || code === 0x98 || code === 0x9e || code === 0x9f) {
						this.state = 'string';
						this.oscLike = code === 0x9d;
					} else if (code === 0x0a || code === 0x0d || code === 0x09) out += ch;
					else if (code < 0x20 || code === 0x7f || (code >= 0x80 && code < 0xa0)) {
						/* other controls */
					} else out += ch;
					break;
				case 'esc':
					if (code === 0x5b) this.state = 'csi';
					else if (code === 0x5d || code === 0x50 || code === 0x58 || code === 0x5e || code === 0x5f) {
						this.state = 'string';
						this.oscLike = code === 0x5d;
					} else if (code >= 0x20 && code <= 0x2f) this.state = 'esc-inter';
					else if (code === 0x1b) this.state = 'esc';
					else this.state = 'text';
					break;
				case 'esc-inter':
					if (code < 0x20 || code > 0x2f) this.state = 'text';
					break;
				case 'csi':
					if (code >= 0x40 && code <= 0x7e) this.state = 'text';
					else if (code === 0x1b) this.state = 'esc';
					else if (code === 0x18 || code === 0x1a) this.state = 'text';
					break;
				case 'string':
					if (code === 0x1b) this.state = 'string-esc';
					else if (code === 0x9c || (this.oscLike && code === 0x07) || code === 0x18 || code === 0x1a) this.state = 'text';
					break;
				case 'string-esc':
					this.state = code === 0x5c ? 'text' : code === 0x1b ? 'string-esc' : 'string';
					break;
			}
		}
		return out;
	}
}

const encoder = new TextEncoder();

/** One terminal's log while its tab is open. */
export class SessionLog {
	readonly started = new Date();
	state: LogState = 'on';
	/** Stopped because it reached LOG_LIMIT. */
	full = false;
	private parts: Uint8Array[] = [];
	private size = 0;
	private decoder = new TextDecoder();
	private printable: Printable | null;

	constructor(
		readonly kind: LogKind,
		private readonly header: boolean
	) {
		this.printable = kind === 'printable' ? new Printable() : null;
		if (header) this.add(encoder.encode(headerLine(this.started)));
	}

	get bytes(): number {
		return this.size;
	}

	/** Output from the server. */
	push(data: Uint8Array): void {
		if (this.state !== 'on') return;
		if (this.printable) {
			const text = this.printable.push(this.decoder.decode(data, { stream: true }));
			if (text) this.add(encoder.encode(text));
		} else this.add(data);
	}

	pause(): void {
		if (this.state !== 'on') return;
		this.state = 'paused';
		if (this.header) this.add(encoder.encode(marker('paused', new Date())));
	}

	resume(): void {
		if (this.state !== 'paused') return;
		this.state = 'on';
		this.printable = this.kind === 'printable' ? new Printable() : null;
		if (this.header) this.add(encoder.encode(marker('resumed', new Date())));
	}

	/** Stop for good: nothing more is written while the tab lives. */
	stop(): void {
		if (this.state === 'stopped') return;
		if (this.header) this.add(encoder.encode(marker('stopped', new Date())), true);
		this.state = 'stopped';
	}

	/** Everything kept so far, as one buffer. */
	data(): Uint8Array {
		if (this.parts.length > 1) {
			const all = new Uint8Array(this.size);
			let at = 0;
			for (const p of this.parts) {
				all.set(p, at);
				at += p.length;
			}
			this.parts = [all];
		}
		return this.parts[0] ?? new Uint8Array();
	}

	private add(bytes: Uint8Array, force = false): void {
		if (!bytes.length) return;
		if (!force && this.size + bytes.length > LOG_LIMIT) {
			this.full = true;
			this.stop();
			return;
		}
		// The caller's buffer may be reused: keep a copy.
		this.parts.push(bytes.slice());
		this.size += bytes.length;
	}
}

/** A log open in the log viewer. */
export interface ViewedLog {
	name: string;
	bytes: Uint8Array;
	/** Reads the log again (a tab's log that is still being written). */
	reload?: () => Uint8Array;
}

/** Offers bytes or text as a file download. */
export function download(name: string, data: Uint8Array | string, type = 'text/plain'): void {
	const blob = new Blob([data as BlobPart], { type });
	const url = URL.createObjectURL(blob);
	const a = document.createElement('a');
	a.href = url;
	a.download = name;
	document.body.append(a);
	a.click();
	a.remove();
	setTimeout(() => URL.revokeObjectURL(url), 10_000);
}
