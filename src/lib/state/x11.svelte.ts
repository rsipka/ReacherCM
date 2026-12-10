/**
 * Which SSH tab the X11 forwarding dialog is open for. Opened from the X11
 * mark in its terminal bar; shown by TabBar.
 */
let tabId = $state<string | null>(null);

export function openX11(id: string): void {
	tabId = id;
}

export function closeX11(): void {
	tabId = null;
}

export function x11TabId(): string | null {
	return tabId;
}

/** Which SSH tab "Run X application…" is open for. */
let runTabId = $state<string | null>(null);

export function openXRun(id: string): void {
	runTabId = id;
}

export function closeXRun(): void {
	runTabId = null;
}

export function xRunTabId(): string | null {
	return runTabId;
}
