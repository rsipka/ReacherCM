/**
 * A finger on the terminal, on a phone or tablet.
 *
 * xterm.js 6 draws its scrollback in a scroll area of its own that a touch
 * does not move, and it has no way to select text by touch. Here:
 *
 *   - One finger dragged up or down scrolls, and keeps going for a moment
 *     after a flick. It scrolls what a mouse wheel would: the scrollback,
 *     the program's own wheel when it tracks the mouse (tmux, vim with
 *     mouse on), or the arrow keys in a full-screen program without it
 *     (less, man), as xterm does for the wheel.
 *   - A press held still selects the word under the finger; dragging on
 *     without lifting stretches the selection; lifting opens the menu
 *     (Copy, Paste, Select all, ...).
 *   - A tap is left alone: xterm focuses its input and the keyboard opens.
 *
 * Two fingers are left to the pinch that changes the font size.
 */

import type { IBufferLine, Terminal } from '@xterm/xterm';

/** How long a finger must stay still before it selects. */
export const HOLD_MS = 450;
/** How far a finger may wander and still be a tap or a hold. */
export const SLOP_PX = 10;
/** How fast a flick keeps scrolling: the speed (px/ms) lost per frame. */
const FRICTION = 0.95;
/** Slower than this (px/ms) when the finger lifts, and nothing glides. */
const MIN_FLING = 0.25;

export interface TouchOptions {
	/** The finger let go of a selection: open the menu there. */
	onMenu: (x: number, y: number) => void;
}

type Mode = 'idle' | 'pending' | 'scroll' | 'select';

/** Where a finger is, as a cell of the screen (row counted in the buffer). */
interface Cell {
	col: number;
	row: number;
}

export function attachTouch(term: Terminal, host: HTMLElement, opts: TouchOptions): () => void {
	let mode: Mode = 'idle';
	let startX = 0;
	let startY = 0;
	let lastY = 0;
	let lastX = 0;
	/** Pixels scrolled but not yet a whole row. */
	let carry = 0;
	/** Recent finger positions, for the speed of a flick. */
	let samples: { t: number; y: number }[] = [];
	let holdTimer: ReturnType<typeof setTimeout> | undefined;
	let glide = 0;
	/** The word first selected, which a drag stretches from. */
	let anchor: { from: number; to: number } | null = null;
	/** When the last touch ended, to tell the webview's own long-press
	 *  context menu from a right click. */
	let touchedAt = 0;

	const screen = (): HTMLElement | null => term.element?.querySelector('.xterm-screen') ?? null;

	function rowHeight(): number {
		const s = screen();
		return s && term.rows ? s.getBoundingClientRect().height / term.rows : 16;
	}

	function cellAt(x: number, y: number): Cell | null {
		const s = screen();
		if (!s || !term.cols || !term.rows) return null;
		const r = s.getBoundingClientRect();
		const col = Math.min(term.cols - 1, Math.max(0, Math.floor(((x - r.left) / r.width) * term.cols)));
		const row = Math.min(term.rows - 1, Math.max(0, Math.floor(((y - r.top) / r.height) * term.rows)));
		return { col, row: term.buffer.active.viewportY + row };
	}

	/** A position as one number, row after row, for comparing and spans. */
	const linear = (c: Cell): number => c.row * term.cols + c.col;

	function charAt(line: IBufferLine | undefined, col: number): string {
		const cell = line?.getCell(col);
		if (!cell) return ' ';
		// The right half of a wide character belongs to the left half.
		if (cell.getWidth() === 0 && col > 0) return charAt(line, col - 1);
		return cell.getChars() || ' ';
	}

	/** The word under a cell, as a span of linear positions, or the cell
	 *  alone when it is a blank or a separator. */
	function wordAt(c: Cell): { from: number; to: number } {
		const line = term.buffer.active.getLine(c.row);
		const sep = term.options.wordSeparator ?? ' ';
		const isWord = (col: number): boolean => {
			const ch = charAt(line, col);
			return ch.trim() !== '' && !sep.includes(ch);
		};
		const base = c.row * term.cols;
		if (!isWord(c.col)) return { from: base + c.col, to: base + c.col };
		let a = c.col;
		let b = c.col;
		while (a > 0 && isWord(a - 1)) a--;
		while (b < term.cols - 1 && isWord(b + 1)) b++;
		return { from: base + a, to: base + b };
	}

	function selectSpan(from: number, to: number): void {
		const cols = term.cols;
		term.select(from % cols, Math.floor(from / cols), to - from + 1);
	}

	/** Scroll by whole rows: positive is towards newer output. */
	function scrollRows(n: number, x: number, y: number): void {
		if (!n) return;
		if (term.modes.mouseTrackingMode !== 'none') {
			// The program wants the wheel: one wheel step per row, where
			// xterm's own wheel handler turns it into the program's report.
			const target = screen();
			const step = rowHeight();
			for (let i = 0; i < Math.abs(n); i++) {
				target?.dispatchEvent(
					new WheelEvent('wheel', {
						deltaY: Math.sign(n) * step,
						deltaMode: WheelEvent.DOM_DELTA_PIXEL,
						clientX: x,
						clientY: y,
						bubbles: true,
						cancelable: true
					})
				);
			}
		} else if (term.buffer.active.type === 'alternate') {
			// A full-screen program without the mouse: arrow keys, as xterm
			// sends for the wheel there.
			const app = term.modes.applicationCursorKeysMode;
			const key = n > 0 ? (app ? '\x1bOB' : '\x1b[B') : app ? '\x1bOA' : '\x1b[A';
			term.input(key.repeat(Math.abs(n)), true);
		} else {
			term.scrollLines(n);
		}
	}

	/** A finger (or a glide) moved the content by `dy` pixels: down is
	 *  positive, which brings older lines into view. */
	function scrollBy(dy: number, x: number, y: number): void {
		carry += dy;
		const h = rowHeight();
		const rows = Math.trunc(carry / h);
		if (!rows) return;
		carry -= rows * h;
		scrollRows(-rows, x, y);
	}

	function stopGlide(): void {
		if (glide) cancelAnimationFrame(glide);
		glide = 0;
	}

	function startGlide(velocity: number, x: number, y: number): void {
		let v = velocity;
		let last = performance.now();
		const frame = (now: number): void => {
			const dt = Math.min(64, now - last);
			last = now;
			scrollBy(v * dt, x, y);
			v *= Math.pow(FRICTION, dt / 16);
			glide = Math.abs(v) > 0.02 ? requestAnimationFrame(frame) : 0;
		};
		glide = requestAnimationFrame(frame);
	}

	function cancelHold(): void {
		clearTimeout(holdTimer);
		holdTimer = undefined;
	}

	function onStart(e: TouchEvent): void {
		stopGlide();
		cancelHold();
		if (e.touches.length !== 1) {
			// A second finger: the pinch's, not ours.
			mode = 'idle';
			return;
		}
		const t = e.touches[0];
		mode = 'pending';
		startX = lastX = t.clientX;
		startY = lastY = t.clientY;
		carry = 0;
		samples = [{ t: e.timeStamp, y: t.clientY }];
		holdTimer = setTimeout(() => {
			holdTimer = undefined;
			if (mode !== 'pending') return;
			const c = cellAt(startX, startY);
			if (!c) return;
			mode = 'select';
			anchor = wordAt(c);
			selectSpan(anchor.from, anchor.to);
			navigator.vibrate?.(10);
		}, HOLD_MS);
	}

	function onMove(e: TouchEvent): void {
		if (mode === 'idle' || e.touches.length !== 1) return;
		const t = e.touches[0];
		if (mode === 'pending') {
			if (Math.hypot(t.clientX - startX, t.clientY - startY) < SLOP_PX) return;
			cancelHold();
			mode = 'scroll';
		}
		e.preventDefault();
		lastX = t.clientX;
		if (mode === 'scroll') {
			scrollBy(t.clientY - lastY, t.clientX, t.clientY);
			lastY = t.clientY;
			samples.push({ t: e.timeStamp, y: t.clientY });
			while (samples.length > 2 && e.timeStamp - samples[0].t > 100) samples.shift();
		} else if (mode === 'select' && anchor) {
			lastY = t.clientY;
			const c = cellAt(t.clientX, t.clientY);
			if (!c) return;
			const at = linear(c);
			if (at < anchor.from) selectSpan(at, anchor.to);
			else selectSpan(anchor.from, Math.max(at, anchor.to));
		}
	}

	function onEnd(e: TouchEvent): void {
		cancelHold();
		touchedAt = performance.now();
		if (e.touches.length) return;
		if (mode === 'scroll') {
			const first = samples[0];
			const last = samples[samples.length - 1];
			const dt = last.t - first.t;
			const v = dt > 0 ? (last.y - first.y) / dt : 0;
			// A finger that stopped before lifting does not glide.
			if (Math.abs(v) > MIN_FLING && e.timeStamp - last.t < 80) startGlide(v, lastX, lastY);
			// Nor does lifting it click or focus anything.
			if (e.cancelable) e.preventDefault();
		} else if (mode === 'select') {
			// No click or focus from the lift: the menu comes instead.
			if (e.cancelable) e.preventDefault();
			const x = lastX;
			const y = lastY;
			setTimeout(() => opts.onMenu(x, y));
		}
		mode = 'idle';
		anchor = null;
	}

	function onCancel(): void {
		cancelHold();
		touchedAt = performance.now();
		mode = 'idle';
		anchor = null;
	}

	/** The webview's own long-press menu event (Android): the hold above
	 *  already handles it, so the right-click handling never sees it. */
	function onContextMenu(e: MouseEvent): void {
		if (mode !== 'idle' || performance.now() - touchedAt < 800) {
			e.preventDefault();
			e.stopImmediatePropagation();
		}
	}

	host.addEventListener('touchstart', onStart, { passive: true });
	host.addEventListener('touchmove', onMove, { passive: false });
	host.addEventListener('touchend', onEnd, { passive: false });
	host.addEventListener('touchcancel', onCancel, { passive: true });
	host.addEventListener('contextmenu', onContextMenu, { capture: true });

	return () => {
		stopGlide();
		cancelHold();
		host.removeEventListener('touchstart', onStart);
		host.removeEventListener('touchmove', onMove);
		host.removeEventListener('touchend', onEnd);
		host.removeEventListener('touchcancel', onCancel);
		host.removeEventListener('contextmenu', onContextMenu, { capture: true });
	};
}
