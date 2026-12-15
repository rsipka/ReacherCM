// Tabs that a session's own page asks for: a Proxmox guest's console, a
// server management session's text console, SSH or VNC. App.svelte opens
// them next to the page that asked.
import type { ProxmoxConsole } from '#lib/ipc/proxmox.js';

export type TabRequest =
	| { kind: 'proxmox-console'; sessionId: string; title: string; console: { kind: 'vnc' | 'term'; target: ProxmoxConsole } }
	| { kind: 'bmc-console'; sessionId: string; port: number; command: string }
	| { kind: 'bmc-vnc'; sessionId: string };

let handler: ((r: TabRequest) => void) | null = null;

export function onTabRequest(h: ((r: TabRequest) => void) | null): void {
	handler = h;
}

export function requestTab(r: TabRequest): void {
	handler?.(r);
}
