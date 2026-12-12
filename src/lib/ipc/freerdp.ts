import { Channel, invoke } from '@tauri-apps/api/core';
import { reserveConnection } from './connect-attempt.js';
import type { RdpOptions } from './rdp';
import { ensureSessionWireguard } from '#lib/state/wireguard.svelte.js';

interface FreerdpLaunchParams {
	host: string;
	port: number;
	username: string;
	domain: string | null;
	password: string | null;
	usePasswordRef: boolean;
	clipboard: 'text' | 'off' | null;
	graphicsPipeline: boolean;
	sharePath: string | null;
	program: string | null;
	rdp?: RdpOptions | null;
}

export function freerdpFind(program: string): Promise<string | null> {
	return invoke('freerdp_find', { program: program || null });
}

export async function freerdpLaunch(
	params: FreerdpLaunchParams,
	sessionId: string,
	onError: (error: string) => void,
	signal?: AbortSignal
): Promise<void> {
	// FreeRDP goes through the session's route by a local port; its
	// WireGuard tunnel is turned on first, after asking.
	await ensureSessionWireguard(sessionId);
	const onFailure = new Channel<string>(onError);
	const attemptId = crypto.randomUUID();
	if (!signal) return invoke('freerdp_launch', { params, sessionId, onFailure, attemptId });

	const reservation = await reserveConnection('freerdp', attemptId, () => !signal.aborted);
	const finish = (accepted: boolean) => invoke<void>('freerdp_finish_launch', { attemptId, reservation, accepted });
	const cancel = () => { void finish(false).catch(() => {}); };
	if (signal.aborted) {
		cancel();
		signal.throwIfAborted();
	}
	signal.addEventListener('abort', cancel, { once: true });
	try {
		await invoke('freerdp_launch', { params, sessionId, onFailure, attemptId, reservation });
		signal.throwIfAborted();
		void finish(true).catch((err) => onError(String(err)));
	} finally {
		signal.removeEventListener('abort', cancel);
	}
}
