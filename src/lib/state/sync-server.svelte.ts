import { invoke } from '@tauri-apps/api/core';
import { t } from '#lib/state/i18n.svelte.js';
import { openSettings } from '#lib/state/shortcuts.svelte.js';
import { addToast } from '#lib/state/toasts.svelte.js';
import { noticeKey, serverCompatibility, type ServerCompatibility, type SyncServerInfo } from '#lib/sync/server-features.js';

interface Account {
	server: string;
	deviceId: string;
}

const NOTICE_KEY = 'reachercm-sync-server-notice';
/** A running server can be upgraded; look again now and then. */
const RECHECK_INTERVAL = 6 * 60 * 60_000;

/** The signed-in server's build and what it may not support; null until checked. */
export const syncServer = $state({
	checked: false,
	info: null as SyncServerInfo | null,
	compat: { unknown: false, missing: [] } as ServerCompatibility,
});

let checkedFor = '';
let checkedAt = 0;
let checking = false;

export function resetSyncServer(): void {
	checkedFor = '';
	checkedAt = 0;
	syncServer.checked = false;
	syncServer.info = null;
	syncServer.compat = { unknown: false, missing: [] };
}

/** Ask the server what it supports. Quiet on failure: sync errors show elsewhere. */
export async function checkSyncServer(account: Account | null, force = false): Promise<void> {
	if (!account) {
		resetSyncServer();
		return;
	}
	const scope = `${account.server}#${account.deviceId}`;
	if (scope !== checkedFor) resetSyncServer();
	if (checking || (!force && checkedFor === scope && Date.now() - checkedAt < RECHECK_INTERVAL)) return;
	checking = true;
	try {
		const info = await invoke<SyncServerInfo | null>('sync_account_server', { deviceId: account.deviceId });
		syncServer.info = info;
		syncServer.compat = serverCompatibility(info);
		syncServer.checked = true;
		checkedFor = scope;
		checkedAt = Date.now();
		if (syncServer.compat.unknown || syncServer.compat.missing.length) notifyOnce(account.server, info);
	} catch {
		// Offline, busy or signed out: try again on the next poll.
	} finally {
		checking = false;
	}
}

/** One toast per server build, so an old server does not nag on every start. */
function notifyOnce(server: string, info: SyncServerInfo | null): void {
	const key = noticeKey(server, info);
	try {
		if (localStorage.getItem(NOTICE_KEY) === key) return;
		localStorage.setItem(NOTICE_KEY, key);
	} catch {
		// Without storage the toast may repeat on the next start; that is fine.
	}
	addToast(t('sync_server.update_toast'), 'warning', 12_000, {
		label: t('sync_server.details'),
		run: () => openSettings('sync'),
	});
}
