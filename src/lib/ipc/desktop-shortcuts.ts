import { Channel, invoke } from '@tauri-apps/api/core';

export type DesktopCaptureEvent =
	| { type: 'key'; scancode: number; extended: boolean; release: boolean }
	| { type: 'released' };

export function desktopShortcutCapture(id: string, protocol: 'rdp' | 'vnc', token: string, handle: (event: DesktopCaptureEvent) => void): Promise<void> {
	const onEvent = new Channel<DesktopCaptureEvent>(handle);
	return invoke('desktop_shortcut_capture', { id, protocol, token, onEvent });
}

export function desktopReleaseShortcuts(token: string): Promise<void> {
	return invoke('desktop_release_shortcuts', { token });
}
