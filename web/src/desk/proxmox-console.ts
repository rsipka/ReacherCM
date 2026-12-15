// `#lib/sessions/proxmox-console.js` in the web app: a console opens in a
// tab of the web app's own (see SessionView.svelte), through the Proxmox
// session's open connection. A browser has no SPICE player, so SPICE opens
// the guest's display over VNC, as Proxmox's own pages do.
import { requestTab } from '../lib/open-tab';
import type { ProxmoxConsole } from '#lib/ipc/proxmox.js';

export type ConsoleKind = 'spice' | 'vnc' | 'term';

export interface ConsoleHost {
	host: string;
	port: number;
}

export function consoleTitle(target: ProxmoxConsole, name: string | null | undefined): string {
	if (target.kind === 'node') return `${name || target.node} shell`;
	const base = name ? `${name} (${target.vmid})` : String(target.vmid);
	return target.serial ? `${base} ${target.serial}` : base;
}

export function openProxmoxConsole(kind: ConsoleKind, target: ProxmoxConsole, _at: ConsoleHost, title: string): void {
	requestTab({ kind: 'proxmox-console', sessionId: target.sessionId, title, console: { kind: kind === 'term' ? 'term' : 'vnc', target } });
}
