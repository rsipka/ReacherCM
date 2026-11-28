import { PREFERENCE_CATALOG, portablePreferences, unavailablePreferenceKeys, type PreferenceKey, type Preferences } from './preference-catalog.ts';
import type { Settings } from '../state/settings-store.js';

type PreferenceMode = 'sync' | 'keep_local' | 'device_only' | 'unavailable';

export interface DevicePreferenceReport {
	syncEnabled: boolean;
	shareLocalValues: boolean;
	modes: Partial<Record<PreferenceKey, PreferenceMode>>;
	localValues: Preferences;
}

const desktopOnly: readonly PreferenceKey[] = [
	'startWithSystem', 'fileEditor', 'fileEditorCommand', 'fileEditorTerminal',
	'freerdpPath', 'winboxPath', 'winboxPassword',
];

export function devicePreferenceReport(
	settings: Settings, skipped: readonly PreferenceKey[],
	syncEnabled: boolean, shareLocalValues: boolean, mobile: boolean,
): DevicePreferenceReport {
	const unavailable = unavailablePreferenceKeys(mobile);
	const modes: DevicePreferenceReport['modes'] = {};
	const localValues: Preferences = {};
	for (const key of Object.keys(PREFERENCE_CATALOG) as PreferenceKey[]) {
		const definition = PREFERENCE_CATALOG[key];
		if (unavailable.includes(key) || (mobile && desktopOnly.includes(key))) {
			modes[key] = 'unavailable';
			continue;
		}
		const mode = definition.kind === 'local' ? 'device_only' : skipped.includes(key) ? 'keep_local' : 'sync';
		modes[key] = mode;
		if (!shareLocalValues || !definition.reportValue || (mode === 'sync' && syncEnabled)) continue;
		const value = settings[key];
		if (definition.kind === 'local') {
			if (definition.deviceValueKind === 'boolean' && typeof value === 'boolean') localValues[key] = String(value);
			if (definition.deviceValueKind === 'enum' && typeof value === 'string' && definition.choices?.includes(value)) {
				localValues[key] = value;
			}
		} else {
			const wire = typeof value === 'string' ? value : JSON.stringify(value);
			Object.assign(localValues, portablePreferences({ [key]: wire }));
		}
	}
	return { syncEnabled, shareLocalValues, modes, localValues };
}
