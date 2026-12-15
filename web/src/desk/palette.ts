// `#lib/state/palette.svelte.js` in the web app: what a server management
// tab asks for (its controller's text console, SSH or VNC) opens as a tab
// of the web app's own.
import { requestTab } from '../lib/open-tab';

export type SessionRequest =
	| { kind: 'bmc-console'; sessionId: string; port: number; command: string }
	| { kind: 'bmc-vnc'; sessionId: string };

export function requestSessionAction(r: SessionRequest): void {
	requestTab(r);
}
