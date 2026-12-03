/**
 * Which SSH tab's server the post-quantum dialog is open for. Opened from the
 * tab's menu or from the PQ mark in its terminal bar; shown by TabBar.
 */
let tabId = $state<string | null>(null);

export function openPqServer(id: string): void {
	tabId = id;
}

export function closePqServer(): void {
	tabId = null;
}

export function pqServerTabId(): string | null {
	return tabId;
}
