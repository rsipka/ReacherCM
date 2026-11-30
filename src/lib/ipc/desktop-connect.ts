import { invoke } from '@tauri-apps/api/core';
import { ensureSessionWireguard } from '#lib/state/wireguard.svelte.js';

/** Reserve the attempt before asking native code to open the desktop. Closing
 *  the tab can then cancel it even if the close reaches native code first. */
export async function prepareDesktopConnect(
	protocol: 'rdp' | 'vnc' | 'spice',
	params: { id: string; host: string; port: number; sessionId?: string | null },
	isClosed: () => boolean
): Promise<string> {
	if (isClosed()) throw new DOMException('Tab closed', 'AbortError');
	await ensureSessionWireguard(params.sessionId, params.host, params.port);
	if (isClosed()) throw new DOMException('Tab closed', 'AbortError');
	const reservation = crypto.randomUUID();
	await invoke('desktop_prepare_connect', { id: params.id, reservation });
	if (isClosed()) {
		void invoke(protocol + '_disconnect', { id: params.id }).catch(() => {});
		throw new DOMException('Tab closed', 'AbortError');
	}
	return reservation;
}
