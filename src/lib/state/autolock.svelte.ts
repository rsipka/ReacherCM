/**
 * Locking Reach by itself: after a stretch without keyboard or mouse use,
 * when the computer's own session locks or sleeps, and when the window is
 * hidden (minimized, in the background on a phone). All are off until switched
 * on in Settings → Security. A lock holds the vault (see `vaultState.held`), so
 * it stays locked until the user opens it from the lock screen; terminals and
 * remote desktops that are already open keep running behind it.
 */
import { listen } from '@tauri-apps/api/event';
import { getSettings } from './settings.svelte';
import { lock, vaultState } from './vault.svelte';

const ACTIVITY = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart'] as const;
const CHECK_EVERY_MS = 15_000;
/** Lock when hidden waits this long, so a file dialog or a glance elsewhere does not lock. */
export const HIDDEN_GRACE_MS = 15_000;

const settings = getSettings();
let lastActivity = Date.now();
let started = false;
let hiddenAt = 0;
let hiddenTimer: ReturnType<typeof setTimeout> | undefined;

export function noteActivity(): void {
	lastActivity = Date.now();
}

/** How long the hidden window has gone without use (of a floating window). */
function hiddenQuiet(): number {
	return Date.now() - Math.max(hiddenAt, lastActivity);
}

/** While hidden with Lock when hidden on: lock once the grace has passed
 *  since hiding or since the last use, whichever is later. */
function armHiddenLock(): void {
	clearTimeout(hiddenTimer);
	if (!document.hidden || !hiddenAt || !settings.lockWhenHidden) return;
	hiddenTimer = setTimeout(() => {
		if (!document.hidden || !settings.lockWhenHidden) return;
		if (hiddenQuiet() >= HIDDEN_GRACE_MS) void lockNow('hidden');
		else armHiddenLock();
	}, Math.max(0, HIDDEN_GRACE_MS - hiddenQuiet()));
}

async function lockNow(reason: string): Promise<void> {
	if (vaultState.locked || !vaultState.hasIdentity) return;
	console.info(`Locking Reach: ${reason}`);
	try {
		await lock();
	} catch (err) {
		console.error('Auto-lock failed:', err);
	}
}

/** Start watching. Safe to call more than once. */
export function startAutoLock(): void {
	if (started) return;
	started = true;

	// Capture phase, so keys typed into a terminal count as activity too.
	for (const kind of ACTIVITY) {
		window.addEventListener(kind, noteActivity, { capture: true, passive: true });
	}

	setInterval(() => {
		const minutes = settings.autoLockMinutes;
		if (minutes > 0 && Date.now() - lastActivity >= minutes * 60_000) {
			void lockNow(`${minutes} minutes without activity`);
		}
	}, CHECK_EVERY_MS);

	// Use of a floating session window (#lib/state/windows) is use of the app.
	void listen('float-activity', noteActivity);

	// Sent by the backend when the OS session locks or the machine sleeps.
	void listen('system-locked', () => {
		if (settings.lockOnSystemLock) void lockNow('the computer locked');
	});

	// On Android, and when the window is hidden, time away counts as idle.
	// Timers may not run while Reach is in the background, so on the way back
	// the time away is checked before it counts as activity.
	document.addEventListener('visibilitychange', () => {
		if (document.hidden) {
			hiddenAt = Date.now();
			clearTimeout(hiddenTimer);
			// Lock when hidden: after a short grace, so a file picker or a
			// quick look at another window does not lock. Use of a floating
			// session window meanwhile is use of the app.
			// Each use restarts the grace, so the lock comes once that use stops.
			armHiddenLock();
			return;
		}
		clearTimeout(hiddenTimer);
		const minutes = settings.autoLockMinutes;
		if (settings.lockWhenHidden && hiddenAt > 0 && hiddenQuiet() >= HIDDEN_GRACE_MS) {
			void lockNow('hidden');
		} else if (minutes > 0 && Date.now() - lastActivity >= minutes * 60_000) {
			void lockNow(`away for more than ${minutes} minutes`);
		} else {
			noteActivity();
		}
		hiddenAt = 0;
	});
}
