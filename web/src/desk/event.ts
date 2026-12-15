// `@tauri-apps/api/event` in the web app: the app's MQTT page listens for
// its connection's events; lib/https.ts sends them here (`emit`).

export type UnlistenFn = () => void;

const listeners = new Map<string, Set<(e: { payload: unknown }) => void>>();

export async function listen<T>(event: string, handler: (e: { payload: T }) => void): Promise<UnlistenFn> {
	let set = listeners.get(event);
	if (!set) listeners.set(event, (set = new Set()));
	const h = handler as (e: { payload: unknown }) => void;
	set.add(h);
	return () => {
		set.delete(h);
		if (set.size === 0) listeners.delete(event);
	};
}

export function emit(event: string, payload: unknown): void {
	for (const h of [...(listeners.get(event) ?? [])]) h({ payload });
}
