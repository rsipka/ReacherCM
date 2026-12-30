import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { isMobile } from '#lib/platform.js';
import { clearLogFolderWarning, logFolderExists, warnAboutLogFolder } from '#lib/state/log-folder.svelte.js';
import { getSettings, onPortableSettingChanged, applyPortableSettings } from '#lib/state/settings.svelte.js';
import { encodePreferences, unavailablePreferenceKeys } from '#lib/sync/preference-catalog.js';
import { devicePreferenceReport } from '#lib/sync/device-preferences.js';
import { setNewsAccount } from '#lib/state/news.svelte.js';
import { checkSyncServer } from '#lib/state/sync-server.svelte.js';
import { defaults } from '#lib/state/settings-store.js';
import {
	incomingPreferences, portablePreferences, readPreferenceJournal, reconcilePreferences, setPreferenceIncluded, supportedPreferenceKeys,
	PREFERENCE_CATALOG_VERSION, PREFERENCE_KEYS, type PreferenceJournal, type PreferenceKey, type PreferencePatch, type PreferenceSnapshot,
} from '#lib/sync/preferences.js';

export interface SyncAccount {
	server: string;
	username: string;
	deviceId: string;
}

export interface SyncChangeHint {
	account: SyncAccount;
	preferences: boolean;
	organization: boolean;
}

interface Journal extends PreferenceJournal {
	scope: string;
	enabled: boolean;
	shareLocalValues: boolean;
}

const STORAGE_KEY = 'reachercm-preference-sync';
const POLL_INTERVAL = 30_000;
const REPORT_INTERVAL = 5 * 60_000;
const mobile = isMobile();
const unavailableOnDevice = unavailablePreferenceKeys(mobile);
const defaultSkipped = readPreferenceJournal({}, unavailableOnDevice).skipped;
let current = $state<SyncAccount | null>(null);
let journal: Journal | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;
let running = false;
let updateEventSubscription: (() => void) | undefined;
let accountRevision = 0;
let resync = false;
let reportTimer: ReturnType<typeof setTimeout> | undefined;
let reporting = false;
let lastReport: { account: SyncAccount; fingerprint: string; at: number } | undefined;

export const preferenceSync = $state({
	enabled: false, skipped: defaultSkipped, supported: null as readonly string[] | null, syncing: false, error: '', online: true,
	shareLocalValues: false,
});

export function getSyncAccount(): SyncAccount | null {
	return current;
}

function scope(account: SyncAccount | null): string {
	return account ? JSON.stringify([account.server, account.username, account.deviceId]) : '';
}

function readJournal(): Journal | null {
	try {
		const value = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null') as Partial<Journal> | null;
		return value && typeof value.scope === 'string'
			// Existing journals were written only when sync was enabled.
			? {
				...readPreferenceJournal(value, unavailableOnDevice), scope: value.scope,
				enabled: value.enabled !== false, shareLocalValues: value.shareLocalValues === true,
			}
			: null;
	} catch {
		return null;
	}
}

function persist(): void {
	try {
		if (journal) localStorage.setItem(STORAGE_KEY, JSON.stringify(journal));
		else localStorage.removeItem(STORAGE_KEY);
	} catch {
		// Local settings remain available if storage is full or disabled.
	}
}

export function bindPreferenceAccount(account: SyncAccount | null): void {
	if (accountRevision && scope(current) === scope(account)) return;
	accountRevision++;
	current = account;
	setNewsAccount(account);
	updateEventSubscription?.();
	clearLogFolderWarning('account');
	const saved = readJournal();
	journal = saved?.scope === scope(account) && account ? saved : null;
	preferenceSync.enabled = journal?.enabled ?? false;
	preferenceSync.shareLocalValues = journal?.shareLocalValues ?? false;
	preferenceSync.skipped = journal?.skipped ?? defaultSkipped;
	preferenceSync.supported = null;
	preferenceSync.error = '';
	persist();
	if (journal?.enabled) schedule();
	scheduleReport();
	void checkSyncServer(account, true);
}

export function setPreferenceSync(enabled: boolean): void {
	if (!current || enabled === preferenceSync.enabled) return;
	const saved = journal ? { catalogVersion: PREFERENCE_CATALOG_VERSION, skipped: journal.skipped, seed: journal.seed } : {};
	journal = {
		scope: scope(current), enabled, shareLocalValues: preferenceSync.shareLocalValues,
		...readPreferenceJournal(saved, unavailableOnDevice),
	};
	preferenceSync.enabled = enabled;
	preferenceSync.skipped = journal.skipped;
	if (!enabled) clearLogFolderWarning('account');
	preferenceSync.error = '';
	persist();
	if (enabled) schedule();
	scheduleReport();
}

function ensureJournal(account: SyncAccount): Journal {
	return journal ??= { scope: scope(account), enabled: false, shareLocalValues: false, ...readPreferenceJournal({}, unavailableOnDevice) };
}

export function setShareLocalPreferenceValues(share: boolean): void {
	if (!current || share === preferenceSync.shareLocalValues) return;
	ensureJournal(current).shareLocalValues = share;
	preferenceSync.shareLocalValues = share;
	persist();
	scheduleReport();
}

export function setPreferenceSyncIncluded(key: PreferenceKey, included: boolean): void {
	if (!current || !PREFERENCE_KEYS.includes(key) || unavailableOnDevice.includes(key)) return;
	const active = ensureJournal(current);
	setPreferenceIncluded(active, key, included);
	if (key === 'sessionLogFolder' && !included) clearLogFolderWarning('account');
	preferenceSync.skipped = active.skipped;
	preferenceSync.error = '';
	persist();
	scheduleReport();
	if (!active.enabled) return;
	if (running) resync = true;
	else schedule();
}

export function startPreferenceSync(): () => void {
	const stopChanges = onPortableSettingChanged((changed) => {
		if (!journal?.enabled) return;
		const included = portablePreferences(changed, journal.skipped);
		if (Object.keys(included).length === 0) return;
		Object.assign(journal.pending, included);
		persist();
		if (running) resync = true;
		else schedule();
	});
	let stopped = false;
	function refreshAccount(): void {
		const revision = accountRevision;
		void invoke<SyncAccount | null>('sync_account_status').then((account) => {
			if (!stopped && revision === accountRevision) bindPreferenceAccount(account);
		}).catch(() => {});
	}
	function updateOnline(): void {
		preferenceSync.online = navigator.onLine;
	}
	function poll(): void {
		updateOnline();
		void syncPreferences().then(reportPreferences);
		if (navigator.onLine) void checkSyncServer(current);
	}
	let lastCatchUp = 0;
	function configureEvents(catchUp = false, reconnect = false): void {
		const active = current !== null && navigator.onLine && (!mobile || !document.hidden);
		if (active && catchUp) lastCatchUp = Date.now();
		void invoke('sync_account_event_state', { active, catchUp, reconnect }).catch(() => {});
	}
	function resume(): void {
		refreshAccount();
		poll();
		configureEvents(Date.now() - lastCatchUp >= POLL_INTERVAL);
	}
	function networkUp(): void {
		refreshAccount();
		poll();
		configureEvents(true, true);
	}
	function networkDown(): void {
		updateOnline();
		configureEvents();
	}
	function visibilityChanged(): void {
		if (!mobile) return;
		if (document.hidden) configureEvents();
		else resume();
	}
	const interval = setInterval(poll, POLL_INTERVAL);
	const unlisten = listen('vault-sync-status', () => {
		if (current) refreshAccount();
	}).catch(() => undefined);
	const events = listen<SyncChangeHint>('sync-account-changed', ({ payload }) => {
		if (!payload.preferences || !current || scope(payload.account) !== scope(current) || !journal?.enabled) return;
		if (running) resync = true;
		else void syncPreferences();
	}).catch(() => undefined);
	void events.then(() => {
		if (stopped) return;
		updateEventSubscription = configureEvents;
		configureEvents();
		refreshAccount();
	});
	window.addEventListener('online', networkUp);
	window.addEventListener('offline', networkDown);
	window.addEventListener('focus', resume);
	document.addEventListener('visibilitychange', visibilityChanged);
	updateOnline();
	return () => {
		stopped = true;
		clearTimeout(timer);
		clearTimeout(reportTimer);
		clearInterval(interval);
		stopChanges();
		void unlisten.then((stop) => stop?.());
		void events.then((stop) => stop?.());
		updateEventSubscription = undefined;
		void invoke('sync_account_event_state', { active: false, catchUp: false, reconnect: false }).catch(() => {});
		window.removeEventListener('online', networkUp);
		window.removeEventListener('offline', networkDown);
		window.removeEventListener('focus', resume);
		document.removeEventListener('visibilitychange', visibilityChanged);
	};
}

function scheduleReport(): void {
	clearTimeout(reportTimer);
	if (current) reportTimer = setTimeout(() => { void reportPreferences(); }, 1_000);
}

async function reportPreferences(): Promise<void> {
	const account = current;
	if (!account || reporting || !navigator.onLine) return;
	const report = devicePreferenceReport(
		getSettings(), journal?.skipped ?? defaultSkipped, journal?.enabled ?? false, journal?.shareLocalValues ?? false, mobile,
	);
	const fingerprint = JSON.stringify(report);
	if (lastReport?.account === account && lastReport.fingerprint === fingerprint &&
		Date.now() - lastReport.at < REPORT_INTERVAL) return;
	reporting = true;
	try {
		await invoke('sync_account_report_preferences', { deviceId: account.deviceId, report });
		lastReport = { account, fingerprint, at: Date.now() };
	} catch (cause) {
		if (current === account && cause === 'sync_account.error_revoked') bindPreferenceAccount(null);
	} finally {
		reporting = false;
	}
}

function schedule(): void {
	clearTimeout(timer);
	timer = setTimeout(() => { void syncPreferences(); }, 700);
}

function request(deviceId: string, patch?: PreferencePatch): Promise<PreferenceSnapshot> {
	return invoke<PreferenceSnapshot>('sync_account_preferences', { deviceId, patch: patch ?? null });
}

export async function syncPreferences(): Promise<void> {
	const account = current;
	const active = journal;
	if (!account || !active?.enabled || active.skipped.length === PREFERENCE_KEYS.length || running) return;
	running = true;
	resync = false;
	preferenceSync.syncing = true;
	preferenceSync.error = '';
	try {
		const folder = active.pending.sessionLogFolder ?? getSettings().sessionLogFolder;
		const canSendFolder = active.skipped.includes('sessionLogFolder') ? false : await logFolderExists(folder);
		if (journal !== active) return;
		const remote = await reconcilePreferences(
			active, async (patch) => {
				const snapshot = await request(account.deviceId, patch);
				if (journal === active) preferenceSync.supported = supportedPreferenceKeys(snapshot);
				return snapshot;
			},
			() => encodePreferences(getSettings()), () => journal === active, persist,
			(changes) => {
				if (changes.sessionLogFolder && (!canSendFolder || changes.sessionLogFolder !== folder)) {
					delete changes.sessionLogFolder;
				}
				return changes;
			},
		);
		if (!remote || journal !== active) return;
		const unavailable = PREFERENCE_KEYS.filter((key) => !preferenceSync.supported?.includes(key));
		const previous = portablePreferences(active.remote, unavailable);
		const incoming = incomingPreferences(previous, remote, active.pending, encodePreferences(defaults));
		const folderToApply = incoming.sessionLogFolder;
		const folderMissing = !!folderToApply && !await logFolderExists(folderToApply);
		if (journal !== active) return;
		if (folderMissing) delete incoming.sessionLogFolder;
		// A local edit to any field may have arrived while checking the folder.
		for (const key of PREFERENCE_KEYS) {
			if (active.skipped.includes(key) || active.pending[key] !== undefined) delete incoming[key];
		}
		applyPortableSettings(incoming);
		for (const key of active.skipped) delete remote[key];
		for (const key of unavailable) {
			if (active.remote[key] !== undefined) remote[key] = active.remote[key];
		}
		active.remote = remote;
		persist();

		const folderStillCurrent = () => journal === active && !active.skipped.includes('sessionLogFolder')
			&& active.remote.sessionLogFolder === folderToApply && active.pending.sessionLogFolder === undefined;
		if (folderMissing && folderStillCurrent()) warnAboutLogFolder(folderToApply, 'account', folderStillCurrent);
		else clearLogFolderWarning('account');
	} catch (cause) {
		if (journal !== active || active.skipped.length === PREFERENCE_KEYS.length) return;
		const error = typeof cause === 'string' && cause.startsWith('sync_account.')
			? cause : 'sync_account.error_server';
		if (error === 'sync_account.error_revoked') bindPreferenceAccount(null);
		if (error !== 'sync_account.busy') preferenceSync.error = error;
	} finally {
		running = false;
		preferenceSync.syncing = false;
		if (journal?.enabled && (resync || journal !== active)) schedule();
	}
}
