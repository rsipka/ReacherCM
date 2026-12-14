// `#lib/state/wireguard.svelte.js` in the web app: a browser has no
// WireGuard tunnels (a route with one is refused before connecting).
export async function ensureSessionWireguard(_sessionId: string | null | undefined, _host?: string, _port?: number): Promise<void> {}
