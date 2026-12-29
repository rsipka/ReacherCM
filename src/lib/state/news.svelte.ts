/**
 * The news popup: at start (Settings > About > News, "Show news at start")
 * and on demand from the same row. See src-tauri/src/news.rs for where the
 * items come from and #lib/news/news for which ones apply.
 */
import { newsFetch } from '#lib/ipc/news.js';
import { currentNews, localized, markSeen, today, unseenNews, type NewsItem } from '#lib/news/news.js';
import { getSettings, updateSetting } from '#lib/state/settings.svelte.js';
import { getLocale } from '#lib/state/i18n.svelte.js';
import { addToast } from '#lib/state/toasts.svelte.js';
import { t } from '#lib/state/i18n.svelte.js';
import { __APP_VERSION__ } from '#lib/version.js';
import { vaultState } from '#lib/state/vault.svelte.js';
import { isPasswordPromptOpen } from '#lib/state/password-prompt.svelte.js';
import { currentQuestion } from '#lib/state/ask.svelte.js';

let items = $state<NewsItem[]>([]);
let open = $state(false);
let loading = $state(false);
let startChecked = false;
let waitTimer: ReturnType<typeof setInterval> | null = null;

export const newsState = {
	get items() { return items; },
	get open() { return open; },
	get loading() { return loading; }
};

/** Title and body of an item in the app's language. */
export function newsText(item: NewsItem): { title: string; body: string } {
	return localized(item, getLocale());
}

async function current(): Promise<NewsItem[]> {
	const feed = await newsFetch();
	return currentNews(feed.items, { day: today(), version: __APP_VERSION__, platform: feed.platform });
}

/** Something else needs the keyboard: the vault is locked or held (the lock
 *  screen), or a password, host key, login or question dialog is open. The
 *  start popup waits for all of them, so it never takes focus from one. */
function busy(): boolean {
	if (vaultState.locked || vaultState.held || isPasswordPromptOpen() || currentQuestion()) return true;
	return typeof document !== 'undefined' && document.querySelector('[aria-modal="true"]') !== null;
}

/** Show the start popup once nothing else needs the keyboard. */
function showWhenFree(): void {
	if (waitTimer) return;
	const tryOpen = () => {
		if (items.length === 0 || busy()) return false;
		if (waitTimer) clearInterval(waitTimer);
		waitTimer = null;
		open = true;
		return true;
	};
	if (!tryOpen()) waitTimer = setInterval(tryOpen, 500);
}

/** The vault locked while the popup was up: take it down, unseen, and show
 *  it again once the vault is open and nothing else is asking. */
export function suspendNews(): void {
	if (!open) return;
	open = false;
	showWhenFree();
}

/** Once per launch: show what this device has not shown yet. Quiet when
 *  offline or when there is nothing new. */
export async function startupNews(): Promise<void> {
	if (startChecked) return;
	startChecked = true;
	const settings = getSettings();
	if (!settings.showNews) return;
	try {
		const feed = await newsFetch();
		const fresh = unseenNews(feed.items, { day: today(), version: __APP_VERSION__, platform: feed.platform }, settings.newsSeen);
		// The setting may have been turned off while the file was read.
		if (fresh.length === 0 || !getSettings().showNews) return;
		items = fresh;
		showWhenFree();
	} catch (err) {
		console.debug('News could not be read:', err);
	}
}

/** Settings > About > News > Show: every current item, seen or not. */
export async function showAllNews(): Promise<void> {
	if (loading) return;
	loading = true;
	try {
		const list = await current();
		if (list.length === 0) {
			addToast(t('news.none'), 'info', 3000);
			return;
		}
		items = list;
		open = true;
	} catch (err) {
		addToast(t('news.failed', { error: String(err) }), 'error', 5000);
	} finally {
		loading = false;
	}
}

/** Closing marks everything that was on screen as shown on this device. */
export function closeNews(): void {
	open = false;
	if (waitTimer) clearInterval(waitTimer);
	waitTimer = null;
	const shown = items.map((item) => item.id);
	const seen = getSettings().newsSeen;
	if (shown.some((id) => !seen.includes(id))) updateSetting('newsSeen', markSeen(seen, shown));
}
