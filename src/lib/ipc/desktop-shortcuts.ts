import { Channel, invoke } from '@tauri-apps/api/core';
import { clearHeldKeys, noteCapturedKey } from '#lib/state/held-keys.svelte.js';

export type DesktopCaptureEvent =
	| { type: 'key'; scancode: number; extended: boolean; release: boolean }
	| { type: 'released' };

export function desktopShortcutCapture(id: string, protocol: 'rdp' | 'vnc', token: string, handle: (event: DesktopCaptureEvent) => void): Promise<void> {
	const onEvent = new Channel<DesktopCaptureEvent>((event) => {
		// The status bar's held keys: these keys reach no DOM event.
		if (event.type === 'key') noteCapturedKey(event.scancode, event.extended, event.release);
		else clearHeldKeys();
		handle(event);
	});
	return invoke('desktop_shortcut_capture', { id, protocol, token, onEvent });
}

export function desktopReleaseShortcuts(token: string): Promise<void> {
	return invoke('desktop_release_shortcuts', { token });
}
