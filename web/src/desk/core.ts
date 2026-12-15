// `@tauri-apps/api/core` in the web app: the app's commands that the web
// app runs itself (its Proxmox and server management pages).
import { webInvoke } from '../lib/https';

export function invoke<T = unknown>(command: string, args?: Record<string, unknown>): Promise<T> {
	return webInvoke(command, args ?? {}) as Promise<T>;
}

/** The app's `Channel`: what a followed log sends (lib/https.ts calls `onmessage`). */
export class Channel<T = unknown> {
	onmessage: (message: T) => void = () => {};
}
