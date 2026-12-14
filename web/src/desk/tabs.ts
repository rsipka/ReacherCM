// `#lib/state/tabs.svelte.js` in the web app: the app's Proxmox and server
// management pages keep their login on a tab object; HttpsPanel.svelte
// makes one for each and lists it here while it is open.

export interface ConnectParams {
	sessionId: string;
	host: string;
	port: number;
	username: string;
}

export interface Tab {
	id: string;
	title: string;
	active: boolean;
	sessionName?: string;
	reconnect?: number;
	pendingConnectionId?: string;
	link?: 'reconnecting' | 'down';
	proxmoxConnectParams?: ConnectParams;
	proxmoxConnectionId?: string;
	bmcConnectParams?: ConnectParams;
	bmcConnectionId?: string;
}

const tabs: Tab[] = [];

export function getTabs(): Tab[] {
	return tabs;
}

export function addTab(tab: Tab): void {
	tabs.push(tab);
}

export function removeTab(tab: Tab): void {
	const at = tabs.indexOf(tab);
	if (at >= 0) tabs.splice(at, 1);
}

export function setTabLink(id: string, link: Tab['link']): void {
	const tab = tabs.find((t) => t.id === id);
	if (tab && tab.link !== link) tab.link = link;
}

export function setProxmoxConnection(id: string, connectionId: string | undefined): void {
	const tab = tabs.find((t) => t.id === id);
	if (tab) tab.proxmoxConnectionId = connectionId;
}

export function setBmcConnection(id: string, connectionId: string | undefined): void {
	const tab = tabs.find((t) => t.id === id);
	if (tab) tab.bmcConnectionId = connectionId;
}
