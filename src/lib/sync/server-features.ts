/**
 * Which sync features the signed-in Reacher CM Sync server supports.
 *
 * The server lists its features in `GET /api/v1/me` (`server.features`).
 * Servers built before that field existed send nothing, so every feature
 * this app relies on counts as possibly missing there. Synced preference
 * keys are checked separately through the preferences response.
 */

/** What the server says about itself; null for a server too old to say. */
export interface SyncServerInfo {
	version: string;
	commit: string;
	features: string[];
}

/** Feature names the app uses, each with the label key shown to the person. */
export const APP_SYNC_FEATURES = {
	preferences: 'sync_server.feature_preferences',
	device_preferences: 'sync_server.feature_device_preferences',
	personal_vaults: 'sync_server.feature_personal_vaults',
	organization_vaults: 'sync_server.feature_organization_vaults',
	key_rotation: 'sync_server.feature_key_rotation',
	vault_restore: 'sync_server.feature_vault_restore',
	applied_reports: 'sync_server.feature_applied_reports',
	managed_vault_removal: 'sync_server.feature_managed_vault_removal',
	vault_device_links: 'sync_server.feature_vault_device_links',
	terminal_history: 'sync_server.feature_terminal_history',
	reacher_link: 'sync_server.feature_reacher_link',
	organization_messages: 'sync_server.feature_organization_messages',
} as const;

export type AppSyncFeature = keyof typeof APP_SYNC_FEATURES;

export interface ServerCompatibility {
	/** The server predates its feature list, so nothing can be confirmed. */
	unknown: boolean;
	/** Features the app uses that the server does not list. */
	missing: AppSyncFeature[];
}

export function serverCompatibility(info: SyncServerInfo | null): ServerCompatibility {
	if (!info) return { unknown: true, missing: [] };
	const listed = new Set(info.features);
	const missing = (Object.keys(APP_SYNC_FEATURES) as AppSyncFeature[]).filter((name) => !listed.has(name));
	return { unknown: false, missing };
}

/** True when the person should hear that some sync features may not work. */
export function needsServerUpdate(compat: ServerCompatibility, missingPreferences: number): boolean {
	return compat.unknown || compat.missing.length > 0 || missingPreferences > 0;
}

/** One notice per server build: the version, or "legacy" when it has none. */
export function noticeKey(server: string, info: SyncServerInfo | null): string {
	return `${server}#${info ? `${info.version}@${info.commit}` : 'legacy'}`;
}
