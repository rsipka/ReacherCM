import { invoke } from '@tauri-apps/api/core';

export type ConnectKind = 's3' | 'mqtt' | 'bmc' | 'proxmox' | 'telnet' | 'serial' | 'freerdp' | 'db' | 'containers' | 'tunnel';

export function cancelConnection(kind: ConnectKind, id: string, reservation: string): Promise<void> {
	return invoke('cancel_connection', { kind, id, reservation });
}

/** Reserve before sending the connect IPC so an earlier close can win. */
export async function reserveConnection(kind: ConnectKind, id: string, isCurrent: () => boolean): Promise<string> {
	if (!isCurrent()) throw new DOMException('Connection cancelled', 'AbortError');
	const reservation = crypto.randomUUID();
	await invoke('prepare_connection', { kind, id, reservation });
	if (!isCurrent()) {
		void cancelConnection(kind, id, reservation).catch(() => {});
		throw new DOMException('Connection cancelled', 'AbortError');
	}
	return reservation;
}

/** For callers that cancel a specific attempt rather than disconnect a tab ID. */
export async function connectWithSignal<T>(
	kind: ConnectKind,
	id: string,
	signal: AbortSignal | undefined,
	connect: (reservation: string | null) => Promise<T>
): Promise<T> {
	if (!signal) return connect(null);
	const reservation = await reserveConnection(kind, id, () => !signal.aborted);
	const cancel = () => { void cancelConnection(kind, id, reservation).catch(() => {}); };
	if (signal.aborted) {
		cancel();
		throw new DOMException('Connection cancelled', 'AbortError');
	}
	signal.addEventListener('abort', cancel, { once: true });
	try {
		return await connect(reservation);
	} finally {
		signal.removeEventListener('abort', cancel);
	}
}
