/**
 * X11 forwarding helpers for the terminal bar and its dialog.
 */
import type { X11State } from '#lib/ipc/ssh.js';

/** The mark's colour: working, waiting, or something to look at. */
export function x11Tone(state: X11State): 'ok' | 'wait' | 'warn' {
	if (state === 'on') return 'ok';
	if (state === 'waiting') return 'wait';
	return 'warn';
}

/** Minutes, rounded up, for "new windows allowed for N more minutes". */
export function minutesLeft(secs: number): number {
	return Math.max(0, Math.ceil(secs / 60));
}

/**
 * Typed into a tmux pane: takes DISPLAY from the tmux session, which tmux
 * updates on every attach (update-environment), into this shell. sh, bash
 * and zsh syntax; `-t $TMUX_PANE` finds the session the pane is shown in.
 */
export const TMUX_DISPLAY_REFRESH = 'eval "$(tmux show-environment -s -t "$TMUX_PANE" DISPLAY 2>/dev/null)"';

/** Whether a local failure is about xauth, where Trusted is the way out. */
export function needsXauth(reason: string | null): boolean {
	return !!reason && /xauth/i.test(reason);
}

/** How many commands each session remembers. */
export const RECENT_MAX = 10;

/** The recent commands list after running `command`: it first, no repeats. */
export function remember(list: string[], command: string): string[] {
	const c = command.trim();
	if (!c) return list;
	return [c, ...list.filter((x) => x !== c)].slice(0, RECENT_MAX);
}

/** Why a program ended, in short, or null while it runs or when it ended well. */
export function endReason(app: { running: boolean; exitCode: number | null; output: string }): 'not_found' | 'no_display' | 'failed' | null {
	if (app.running) return null;
	if (app.exitCode === 127 || (app.exitCode !== 0 && /command not found|not found$/im.test(app.output))) return 'not_found';
	if (/cannot open display|can't open display|unable to open display/i.test(app.output)) return 'no_display';
	if (app.exitCode !== null && app.exitCode !== 0) return 'failed';
	return null;
}

/** Whether a tab's session asks for X11 forwarding (for the tab menu). */
export function asksForX11(lines: string[] | undefined | null, x11Desktop: boolean): boolean {
	if (x11Desktop) return true;
	for (const l of lines ?? []) {
		const m = /^\s*forwardx11(?:\s*=\s*|\s+)(\S+)/i.exec(l);
		if (m) return m[1].toLowerCase() === 'yes';
	}
	return false;
}
