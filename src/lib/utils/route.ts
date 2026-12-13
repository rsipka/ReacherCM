/** How a connection reaches its server when not directly, as short text for
 *  tooltips: the session list and the terminal bar say it the same way. */

export interface Hop {
	host: string;
	port?: number | null;
	username?: string | null;
}

/** `user@host → user@host2:2222`: the port only when it is not ssh's own. */
export function formatHops(hops: Hop[]): string {
	return hops.map((j) => `${j.username ? `${j.username}@` : ''}${j.host}${j.port && j.port !== 22 ? `:${j.port}` : ''}`).join(' → ');
}

export interface ProxyLike {
	proxy_type: string;
	host: string;
	port: number;
}

export function formatProxyAddress(p: ProxyLike): string {
	return `${p.host}:${p.port}`;
}

/** SVG paths of the marks: a route for jump hosts, a globe for a proxy, a
 *  shield for a WireGuard tunnel. */
export const ROUTE_ICON = {
	jump: 'M9 19h8.5a3.5 3.5 0 0 0 0-7h-11a3.5 3.5 0 0 1 0-7H15M6 16a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM18 2a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
	proxy: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3a14 14 0 0 1 0 18a14 14 0 0 1 0-18',
	/** A shield with a lock's keyhole: a WireGuard tunnel. */
	wireguard: 'M12 3l7 3v6c0 4.5-3 7.6-7 9-4-1.4-7-4.5-7-9V6zM12 10v4'
};

/** The jump chain a session editor saves: none for a desktop session, when
 *  "Use jump host" is off, or when every hop was removed. Never the chain the
 *  session had before, so taking jump hosts away sticks. */
export function jumpChainToSave<T>(desktop: boolean, enabled: boolean, hops: T[]): T[] | null {
	return !desktop && enabled && hops.length > 0 ? hops : null;
}

/** A session's route ("Connect through") step, as the editor and the
 *  backend keep it (see `RouteStep` in `#lib/ipc/sessions`). */
export type RouteStepLike =
	| { type: 'wireguard'; id: string }
	| ({ type: 'proxy' } & ProxyLike & { username?: string | null; password?: string | null; password_ref?: unknown })
	| { type: 'ssh'; session_id: string }
	| { type: 'jump'; host: string; port: number; username: string; auth_method: unknown }
	| { type: 'link'; server: string; agent: string; name?: string };

interface RouteSource {
	kind?: string | null;
	route?: RouteStepLike[] | null;
	wireguard_id?: string | null;
	proxy?: (ProxyLike & { username?: string | null; password?: string | null; password_ref?: unknown }) | null;
	via_session_id?: string | null;
	jump_chain?: unknown[] | null;
}

/** The session types that open a network connection of their own, and so
 *  can go through a route. */
export const ROUTE_KINDS = ['ssh', 'telnet', 'rdp', 'vnc', 'spice', 'web', 'winbox', 'ftp', 'bmc', 'proxmox', 'mqtt', 's3'];

/** A session's route as the editor shows it: its "Connect through", or for
 *  a session saved before that existed, what it had then (a WireGuard
 *  tunnel; an SSH session's proxy, which it used only without jump hosts;
 *  a VNC or SPICE session's SSH session). */
export function routeOf(s: RouteSource): RouteStepLike[] {
	if (s.route?.length) return s.route.map((step) => ({ ...step }));
	const kind = s.kind ?? 'ssh';
	if ((kind === 'vnc' || kind === 'spice') && s.via_session_id) return [{ type: 'ssh', session_id: s.via_session_id }];
	const out: RouteStepLike[] = [];
	if (s.wireguard_id) out.push({ type: 'wireguard', id: s.wireguard_id });
	if (kind === 'ssh' && s.proxy && !s.jump_chain?.length) out.push({ type: 'proxy', ...s.proxy });
	return out;
}

/** What the editor saves for a route: the route itself, and the fields older
 *  builds read. A route those fields say exactly is saved as them alone, so
 *  a session that did not change reads as it did before; any other is saved
 *  as `route`, with those fields set as near as they come (the tunnel to
 *  turn on), and an older build follows only that part. */
export function routeToSave(kind: string, steps: RouteStepLike[]): {
	route: RouteStepLike[] | null;
	wireguard_id: string | null;
	proxy: Extract<RouteStepLike, { type: 'proxy' }> | null;
	via_session_id: string | null;
} {
	const usable = ROUTE_KINDS.includes(kind) ? tidyRoute(steps) : [];
	const wg = usable[0]?.type === 'wireguard' ? usable[0].id : null;
	const rest = wg ? usable.slice(1) : usable;
	const none = { route: null, wireguard_id: wg, proxy: null, via_session_id: null };
	if (rest.length === 0) return none;
	const only = rest.length === 1 ? rest[0] : null;
	if (!wg && only?.type === 'proxy' && kind === 'ssh') return { ...none, proxy: only };
	if (!wg && only?.type === 'ssh' && (kind === 'vnc' || kind === 'spice')) return { ...none, via_session_id: only.session_id };
	return { ...none, route: usable };
}

/** The steps that can be used, as the backend keeps them: WireGuard or a
 *  Reacher Link agent only first, a proxy with a host and port, an SSH step
 *  with a session. */
export function tidyRoute(steps: RouteStepLike[]): RouteStepLike[] {
	return steps.filter((step, i) => {
		if (step.type === 'wireguard') return i === 0 && !!step.id;
		if (step.type === 'proxy') return !!step.host.trim() && step.port > 0;
		if (step.type === 'jump') return !!step.host.trim() && step.port > 0 && !!step.username.trim();
		if (step.type === 'link') return i === 0 && !!step.server && !!step.agent;
		return !!step.session_id;
	});
}
