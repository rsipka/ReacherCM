import {
	DEFAULT_SKIPPED_KEYS, LEGACY_PREFERENCE_KEYS, PREFERENCE_KEYS, portablePreferences,
	type PreferenceKey, type Preferences,
} from './preference-catalog.ts';

export { PREFERENCE_KEYS, portablePreferences };
export type { PreferenceKey, Preferences };

export function acknowledgePreferences(pending: Preferences, sent: Preferences): void {
	for (const key of PREFERENCE_KEYS) {
		if (pending[key] === sent[key]) delete pending[key];
	}
}

export function incomingPreferences(
	previous: Preferences, current: Preferences, pending: Preferences, defaults: Preferences
): Preferences {
	const applied: Preferences = {};
	for (const key of PREFERENCE_KEYS) {
		if (pending[key] !== undefined) continue;
		const value = current[key] ?? (previous[key] !== undefined ? defaults[key] : undefined);
		if (value !== undefined) Object.assign(applied, { [key]: value });
	}
	return applied;
}

export interface PreferenceSnapshot {
	revision: number;
	values: Preferences;
	conflict: boolean;
	supported?: string[];
}

export interface PreferencePatch {
	revision: number;
	changes: Preferences;
}

export const PREFERENCE_CATALOG_VERSION = 9;

/** Added in catalog 6. A journal from before it never saw them, so the
 *  synced-by-default one is offered from this device and the others stay
 *  local until ticked, as on a new device. */
const SYNCED_SINCE_6: readonly PreferenceKey[] = ['tabStyle'];
const LOCAL_SINCE_6: readonly PreferenceKey[] = ['titlebarButtons', 'updateChannel'];
/** Added in catalog 7, local until ticked: a layout is saved per device. */
const LOCAL_SINCE_7: readonly PreferenceKey[] = ['startLayout'];
/** Added in catalog 8, local until ticked, as the other lock settings. */
const LOCAL_SINCE_8: readonly PreferenceKey[] = ['lockWhenHidden'];
/** Added in catalog 9, local until ticked, as Check for updates. */
const LOCAL_SINCE_9: readonly PreferenceKey[] = ['showNews'];

export interface PreferenceJournal {
	initialized: boolean;
	pending: Preferences;
	remote: Preferences;
	skipped: PreferenceKey[];
	catalogVersion: typeof PREFERENCE_CATALOG_VERSION;
	seed: PreferenceKey[];
}

export function readPreferenceJournal(
	value: Partial<Omit<PreferenceJournal, 'catalogVersion'>> & { catalogVersion?: number },
	unavailable: readonly PreferenceKey[] = [],
): PreferenceJournal {
	const saved = Array.isArray(value.skipped) ? value.skipped : [];
	const savedSeed = Array.isArray(value.seed) ? value.seed : [];
	const legacyExpanded = value.catalogVersion === 2 || value.catalogVersion === 3;
	const previousCatalog = value.catalogVersion === 4;
	const catalog5 = value.catalogVersion === 5;
	const catalog6 = value.catalogVersion === 6;
	const before6 = typeof value.catalogVersion === 'number' && value.catalogVersion < 6;
	const before7 = typeof value.catalogVersion === 'number' && value.catalogVersion < 7;
	const catalog7 = value.catalogVersion === 7;
	const before8 = typeof value.catalogVersion === 'number' && value.catalogVersion < 8;
	const catalog8 = value.catalogVersion === 8;
	const before9 = typeof value.catalogVersion === 'number' && value.catalogVersion < 9;
	const legacySkipped = PREFERENCE_KEYS.filter((key) => saved.includes(key)
		|| (before6 && LOCAL_SINCE_6.includes(key))
		|| (before7 && LOCAL_SINCE_7.includes(key))
		|| (before8 && LOCAL_SINCE_8.includes(key))
		|| (before9 && LOCAL_SINCE_9.includes(key))
		|| (value.catalogVersion === 2 && key === 'sessionLogFolder')
		|| ((legacyExpanded || previousCatalog) && key === 'sessionLogMaskSecrets'));
	// Old journals recorded the whole skip list. Migrate the old default list,
	// and preserve lists that differ because this device chose its own settings.
	const oldDefaults = legacyExpanded && PREFERENCE_KEYS.every((key) => key === 'mobileBarShow' || key === 'sessionLogMaskSecrets'
		|| legacySkipped.includes(key) === !LEGACY_PREFERENCE_KEYS.includes(key));
	const useDefaults = oldDefaults || (!legacyExpanded && !previousCatalog && !catalog5 && !catalog6 && !catalog7 && !catalog8 && value.catalogVersion !== PREFERENCE_CATALOG_VERSION);
	const skipped = PREFERENCE_KEYS.filter((key) => unavailable.includes(key) || (useDefaults
		? DEFAULT_SKIPPED_KEYS.includes(key) || (!oldDefaults && legacySkipped.includes(key))
		: legacySkipped.includes(key)));
	return {
		initialized: value.initialized === true,
		catalogVersion: PREFERENCE_CATALOG_VERSION,
		seed: PREFERENCE_KEYS.filter((key) => !skipped.includes(key) && (savedSeed.includes(key)
			|| (before6 && SYNCED_SINCE_6.includes(key))
			|| (useDefaults && (value.initialized !== true || !LEGACY_PREFERENCE_KEYS.includes(key))))),
		pending: portablePreferences(value.pending, skipped),
		remote: portablePreferences(value.remote, skipped),
		skipped,
	};
}

export function supportedPreferenceKeys(snapshot: PreferenceSnapshot): readonly string[] {
	return snapshot.supported ?? LEGACY_PREFERENCE_KEYS;
}

export function setPreferenceIncluded(journal: PreferenceJournal, key: PreferenceKey, included: boolean): void {
	if (included === !journal.skipped.includes(key)) return;
	if (included) {
		journal.skipped = journal.skipped.filter((skipped) => skipped !== key);
		journal.seed.push(key);
	} else {
		journal.skipped = [...journal.skipped, key];
		journal.seed = journal.seed.filter((seed) => seed !== key);
		delete journal.pending[key];
		delete journal.remote[key];
	}
}

/** Rebase the local field queue onto the most recent server revision. */
export async function reconcilePreferences(
	journal: PreferenceJournal,
	request: (patch?: PreferencePatch) => Promise<PreferenceSnapshot>,
	local: () => Preferences,
	active: () => boolean,
	persist: () => void,
	filterOutgoing: (changes: Preferences) => Preferences = (changes) => changes,
): Promise<Preferences | undefined> {
	if (journal.skipped.length === PREFERENCE_KEYS.length) return;
	let snapshot = await request();
	if (!active() || journal.skipped.length === PREFERENCE_KEYS.length) return;
	for (let attempt = 0; attempt < 3; attempt++) {
		const supported = supportedPreferenceKeys(snapshot);
		const excluded = PREFERENCE_KEYS.filter((key) => journal.skipped.includes(key) || !supported.includes(key));
		const initialAccount = !journal.initialized && snapshot.revision === 0;
		const initial = PREFERENCE_KEYS.filter((key) => initialAccount
			|| (journal.seed.includes(key) && snapshot.values[key] === undefined));
		const seed = initial.length > 0 ? portablePreferences(local(), excluded) : {};
		const sent = filterOutgoing(portablePreferences({
			...Object.fromEntries(initial.map((key) => [key, seed[key]])),
			...journal.pending,
		}, excluded));

		journal.seed = journal.seed.filter((key) => !supported.includes(key) || snapshot.values[key] === undefined);
		if (Object.keys(sent).length === 0) break;
		snapshot = await request({ revision: snapshot.revision, changes: sent });
		if (!active()) return;
		if (!snapshot.conflict) {
			acknowledgePreferences(journal.pending, sent);
			journal.seed = journal.seed.filter((key) => sent[key] === undefined);
			break;
		}
	}
	journal.initialized = true;
	persist();
	const unsupported = PREFERENCE_KEYS.filter((key) => !supportedPreferenceKeys(snapshot).includes(key));
	return portablePreferences(snapshot.values, [...journal.skipped, ...unsupported]);
}
