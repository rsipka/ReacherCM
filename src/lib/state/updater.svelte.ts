import { Update } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isIos, isMobile } from '#lib/platform.js';
import { getSettings, updateSetting } from '#lib/state/settings.svelte.js';
import type { UpdateChannel } from '#lib/state/settings-store.js';
import { REPO_URL } from '#lib/brand.js';
import { addToast } from '#lib/state/toasts.svelte.js';
import { t } from '#lib/state/i18n.svelte.js';

interface MobileUpdate {
	version: string;
	url: string;
	notes: string | null;
}
let mobileUrl = $state<string | null>(null);

let checkingUpdates = $state(false);
let updateAvailable = $state(false);
let updateVersion = $state<string | null>(null);
let updateNotes = $state<string | null>(null);
let downloading = $state(false);
let downloadProgress = $state(0);
let installing = $state(false);
let startupBlocking = $state(false);
let downloadAttempts = $state(0);
let error = $state<string | null>(null);
let dismissed = $state(false);
// Update is downloaded + installed and waiting for a relaunch decision. The
// relaunch is NOT fired automatically so the UI can confirm first when active
// SSH sessions would be terminated.
let readyToRelaunch = $state(false);
// User chose to postpone the relaunch; the staged update applies on next start.
let relaunchPostponed = $state(false);
// The What's new dialog (the banner's Info button, Settings > About).
let whatsNewOpen = $state(false);

let periodicInterval: ReturnType<typeof setInterval> | null = null;

export function getUpdaterState() {
	return {
		get checkingUpdates() { return checkingUpdates; },
		get updateAvailable() { return updateAvailable; },
		get updateVersion() { return updateVersion; },
		get updateNotes() { return updateNotes; },
		get downloading() { return downloading; },
		get downloadProgress() { return downloadProgress; },
		get installing() { return installing; },
		get startupBlocking() { return startupBlocking; },
		get downloadAttempts() { return downloadAttempts; },
		get error() { return error; },
		get dismissed() { return dismissed; },
		get readyToRelaunch() { return readyToRelaunch; },
		get relaunchPostponed() { return relaunchPostponed; },
		/** The update is a download link (a phone), not an in-place install. */
		get isDownloadLink() { return mobileUrl !== null; },
		get whatsNewOpen() { return whatsNewOpen; },
		/** The new version's GitHub release, where its full notes and files are. */
		get releasePageUrl() { return releasePageUrl(updateVersion); }
	};
}

/** The release page of a version from the feed. Built from a version that
 *  looks like one, so the feed cannot point the link anywhere else. */
export function releasePageUrl(version: string | null): string {
	const v = (version ?? '').trim().replace(/^v/, '');
	return /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(v)
		? `${REPO_URL}/releases/tag/v${v}`
		: `${REPO_URL}/releases`;
}

export function openWhatsNew(): void {
	whatsNewOpen = true;
}

export function closeWhatsNew(): void {
	whatsNewOpen = false;
}

let cachedUpdate: Update | null = null;
let channelRevision = 0;
let checkInFlight: { revision: number; promise: Promise<boolean> } | null = null;

function replaceUpdate(update: Update | null, mobile: MobileUpdate | null = null): void {
	void cachedUpdate?.close().catch(console.error);
	cachedUpdate = update;
	mobileUrl = mobile?.url ?? null;
	updateVersion = update?.version ?? mobile?.version ?? null;
	updateNotes = update?.body ?? mobile?.notes ?? null;
	updateAvailable = updateVersion !== null;
}

function installingOrStaged(): boolean {
	return downloading || installing || readyToRelaunch || relaunchPostponed;
}

export function setUpdateChannel(channel: UpdateChannel): void {
	if (getSettings().updateChannel === channel || checkingUpdates || installingOrStaged()) return;
	updateSetting('updateChannel', channel);
	channelRevision++;
	replaceUpdate(null);
	startupBlocking = false;
	downloadAttempts = 0;
	dismissed = false;
	error = null;
}

function checkForUpdate(): Promise<boolean> {
	if (isIos() || installingOrStaged()) return Promise.resolve(false);
	const revision = channelRevision;
	if (checkInFlight?.revision !== revision) {
		const channel = getSettings().updateChannel;
		const promise = runUpdateCheck(channel, revision).finally(() => {
			if (checkInFlight?.promise === promise) checkInFlight = null;
		});
		checkInFlight = { revision, promise };
	}
	return checkInFlight.promise;
}

async function runUpdateCheck(channel: UpdateChannel, revision: number): Promise<boolean> {
	try {
		error = null;
		if (isMobile()) {
			const found = await invoke<MobileUpdate | null>('app_update_check', { channel });
			if (revision !== channelRevision) return false;
			replaceUpdate(null, found);
			return !!found;
		}
		const found = await invoke<ConstructorParameters<typeof Update>[0] | null>('app_update_check', { channel });
		const update = found ? new Update(found) : null;
		if (revision !== channelRevision || installingOrStaged()) {
			void update?.close().catch(console.error);
			return false;
		}
		replaceUpdate(update);
		return update !== null;
	} catch (e) {
		console.error('Update check failed:', e);
		if (revision === channelRevision && !installingOrStaged()) {
			error = e instanceof Error ? e.message : String(e);
		}
		return false;
	}
}

/** Settings > About > Check for updates. Off: nothing is fetched unless
 *  the user presses Check now. */
function automaticChecksOn(): boolean {
	return getSettings().checkForUpdates;
}

export async function startupUpdateCheck(): Promise<void> {
	if (!automaticChecksOn()) return;
	const found = await checkForUpdate();
	// A phone gets the banner, not the dialog: there is nothing to install in
	// place, only a link to open.
	if (found && !isMobile()) {
		startupBlocking = true;
	}
}

export async function downloadAndInstall(): Promise<void> {
	if (mobileUrl) {
		try {
			await openUrl(mobileUrl);
			dismissed = true;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
		return;
	}
	if (!cachedUpdate || downloading || installing) return;

	try {
		error = null;
		downloading = true;
		downloadProgress = 0;

		let contentLength = 0;
		let downloaded = 0;

		await cachedUpdate.downloadAndInstall((event) => {
			if (event.event === 'Started') {
				contentLength = event.data.contentLength ?? 0;
			} else if (event.event === 'Progress') {
				downloaded += event.data.chunkLength;
				if (contentLength > 0) {
					downloadProgress = Math.round((downloaded / contentLength) * 100);
				}
			} else if (event.event === 'Finished') {
				downloading = false;
				installing = true;
			}
		});

		// Update is staged; hand off to the caller (AppShell) to confirm before
		// relaunching when active SSH sessions would be terminated.
		installing = false;
		relaunchPostponed = false;
		readyToRelaunch = true;
	} catch (e) {
		downloading = false;
		installing = false;
		downloadAttempts++;
		error = e instanceof Error ? e.message : String(e);
		console.error('Download/install failed:', e);
	}
}

/** Relaunch into the freshly-installed update now. Terminates SSH sessions. */
export async function relaunchNow(): Promise<void> {
	readyToRelaunch = false;
	relaunchPostponed = false;
	try {
		await relaunch();
	} catch (e) {
		error = e instanceof Error ? e.message : String(e);
		console.error('Relaunch failed:', e);
	}
}

/** Keep the staged update but don't restart now; it applies on next launch. */
export function postponeRelaunch(): void {
	readyToRelaunch = false;
	relaunchPostponed = true;
}

/** Shared action for the application menu and Settings → About. */
export async function checkForUpdatesNow(): Promise<void> {
	if (isIos() || checkingUpdates || installingOrStaged()) return;
	checkingUpdates = true;
	try {
		const found = await checkForUpdate();
		if (found) dismissed = false;
		else if (error) addToast(t('settings.update_check_failed', { error }), 'error');
		else addToast(t('settings.update_up_to_date'), 'success');
	} finally {
		checkingUpdates = false;
	}
}

export function dismissUpdate(): void {
	dismissed = true;
}

export function skipStartupUpdate(): void {
	startupBlocking = false;
}

export function startPeriodicChecks(): void {
	stopPeriodicChecks();
	periodicInterval = setInterval(async () => {
		if (automaticChecksOn() && !installingOrStaged() && !startupBlocking) {
			const found = await checkForUpdate();
			if (found) {
				dismissed = false;
			}
		}
	}, 45 * 60 * 1000);
}

export function stopPeriodicChecks(): void {
	if (periodicInterval) {
		clearInterval(periodicInterval);
		periodicInterval = null;
	}
}
