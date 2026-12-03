/**
 * The command being typed at the shell prompt, read from the screen, so the
 * command picker (Ctrl+Shift+R) can start from it and replace it.
 *
 * Where the command starts is noted when the shell says so (OSC 133;B, the
 * end of the prompt), or else at the first key typed on a fresh line: the
 * cursor is then just past the prompt. Enter, Ctrl+C and Ctrl+D start a
 * fresh line. From that spot to the end of the line (and the rows it wraps
 * onto) is what is typed, whatever keys built it: arrows, Tab completion or
 * a line recalled from the shell's own history all show on screen.
 *
 * When the screen no longer fits (output came in between, a full-screen
 * program is open, the start scrolled away) nothing is read, and the picker
 * pastes as before without replacing anything.
 */

/** The parts of xterm's buffer this reads; a plain object in the tests. */
export interface ScreenLine {
	isWrapped: boolean;
	translateToString(trimRight?: boolean, startColumn?: number, endColumn?: number): string;
}

export interface Screen {
	/** 'alternate' while a full-screen program (vim, less) has the screen. */
	type: string;
	/** Absolute row of the cursor (scrollback included). */
	cursorRow: number;
	cursorX: number;
	getLine(row: number): ScreenLine | undefined;
}

/** What is typed, split at the cursor. */
export interface TypedLine {
	before: string;
	after: string;
}

/** A row that moves with the buffer and goes away when it scrolls out. */
export interface Mark {
	readonly line: number;
	readonly isDisposed: boolean;
	dispose(): void;
}

/** The longest typed line read: a command, not a pasted file. */
const MAX_CHARS = 4096;

/**
 * What is typed from (row, col) up to the end of that line, or null when
 * the cursor is not on it.
 */
export function readTyped(screen: Screen, row: number, col: number): TypedLine | null {
	if (screen.type === 'alternate') return null;
	const cursorRow = screen.cursorRow;
	if (row < 0 || cursorRow < row) return null;
	if (cursorRow === row && screen.cursorX < col) return null;
	// Every row from the start to the cursor must be the same line wrapped
	// on; a row of its own means output came in between.
	for (let r = row + 1; r <= cursorRow; r++) {
		if (!screen.getLine(r)?.isWrapped) return null;
	}
	let before = '';
	for (let r = row; r <= cursorRow; r++) {
		const line = screen.getLine(r);
		if (!line) return null;
		const start = r === row ? col : 0;
		before += r === cursorRow ? line.translateToString(false, start, screen.cursorX) : line.translateToString(false, start);
	}
	let after = screen.getLine(cursorRow)?.translateToString(false, screen.cursorX) ?? '';
	for (let r = cursorRow + 1; screen.getLine(r)?.isWrapped; r++) {
		after += screen.getLine(r)!.translateToString(false);
	}
	// The rest of the row is blank cells, not typed spaces.
	after = after.trimEnd();
	if (before.length + after.length > MAX_CHARS) return null;
	return { before, after };
}

/**
 * Keys that erase a typed line where it stands: the cursor to its end, then
 * Backspace over all of it. Works in any line editor (bash, zsh, fish,
 * PowerShell, cmd, router CLIs); Ctrl+U does not.
 */
export function eraseKeys(line: TypedLine, appCursor: boolean): string {
	const right = appCursor ? '\x1bOC' : '\x1b[C';
	const after = Array.from(line.after).length;
	const all = Array.from(line.before).length + after;
	return right.repeat(after) + '\x7f'.repeat(all);
}

/**
 * What xterm sends on its own rather than for a key: focus in/out and
 * answers to the server's questions (cursor place, device attributes).
 */
export function isTerminalReport(data: string): boolean {
	return /^\x1b\[(?:[IO]|\??[\d;]*[Rn]|[>?]?[\d;]*c)$/.test(data) || /^\x1b\][\s\S]*(?:\x07|\x1b\\)$/.test(data) || /^\x1bP[\s\S]*\x1b\\$/.test(data);
}

/** Keys after which the next key starts a new command. */
function endsLine(data: string): boolean {
	return /[\r\n\x03\x04]/.test(data);
}

/**
 * Follows one terminal's prompt. `mark()` makes a mark at the cursor's row
 * (xterm's registerMarker(0)).
 */
export class PromptTracker {
	private start: { mark: Mark; col: number } | null = null;
	private fresh = true;
	private screen: () => Screen;
	private mark: () => Mark | undefined;

	constructor(screen: () => Screen, mark: () => Mark | undefined) {
		this.screen = screen;
		this.mark = mark;
	}

	/** OSC 133;B: the prompt ends at the cursor. */
	promptEnd(): void {
		this.set();
		this.fresh = false;
	}

	/** A key the user typed, before it goes out. */
	key(data: string): void {
		if (endsLine(data)) {
			this.fresh = true;
			return;
		}
		if (this.fresh || !this.start || this.start.mark.isDisposed) {
			this.set();
			this.fresh = false;
		}
	}

	/** What is typed now, or null when it cannot be told. */
	typed(): TypedLine | null {
		if (this.fresh) {
			// Nothing typed since the last Enter: the cursor stands at the
			// prompt, unless output is still coming.
			return null;
		}
		const s = this.start;
		if (!s || s.mark.isDisposed) return null;
		return readTyped(this.screen(), s.mark.line, s.col);
	}

	/** Where the typed line starts, for placing a pop-up beside it. */
	startCell(): { row: number; col: number } | null {
		const s = this.start;
		if (this.fresh || !s || s.mark.isDisposed) return null;
		return { row: s.mark.line, col: s.col };
	}

	dispose(): void {
		this.start?.mark.dispose();
		this.start = null;
	}

	private set(): void {
		this.start?.mark.dispose();
		const mark = this.mark();
		this.start = mark ? { mark, col: this.screen().cursorX } : null;
	}
}
