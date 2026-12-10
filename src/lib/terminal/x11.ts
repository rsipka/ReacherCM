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
