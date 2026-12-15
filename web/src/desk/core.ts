// `@tauri-apps/api/core` in the web app: the app's commands that the web
// app runs itself (its Proxmox and server management pages).
import { webInvoke } from '../lib/https';

export function invoke<T = unknown>(command: string, args?: Record<string, unknown>): Promise<T> {
	return webInvoke(command, args ?? {}) as Promise<T>;
}
