/**
 * The news popup: at start (Settings > About > News, "Show news at start")
 * and on demand from the same row. See src-tauri/src/news.rs for where the
 * items come from and #lib/news/news for which ones apply.
 *
 * It also shows the messages of the signed-in Sync account's organizations
 * (#lib/news/messages). Those come from the person's own organization, so
 * the setting for the project's news does not turn them off.
 */
import { newsFetch, syncAccountMessages, syncAccountMessageSeen } from '#lib/ipc/news.js';
import { currentNews, localized, markSeen, today, unseenNews, type NewsItem } from '#lib/news/news.js';
import {
	currentMessages, itemsFor, messageItem, sameSignIn, startMessages, unreportedMessages,
	type AccountMessages, type MessageAccount, type OrganizationMessage, type PopupItem
} from '#lib/news/messages.js';
import { getSettings, updateSetting } from '#lib/state/settings.svelte.js';
import { getLocale } from '#lib/state/i18n.svelte.js';
import { addToast } from '#lib/state/toasts.svelte.js';
import { t } from '#lib/state/i18n.svelte.js';
import { __APP_VERSION__ } from '#lib/version.js';
import { vaultState } from '#lib/state/vault.svelte.js';
import { isPasswordPromptOpen } from '#lib/state/password-prompt.svelte.js';
import { currentQuestion } from '#lib/state/ask.svelte.js';

let items = $state<PopupItem[]>([]);
let open = $state(false);
let loading = $state(false);
let startChecked = false;
let waitTimer: ReturnType<typeof setInterval> | null = null;
/** What the waiting popup is for: the start check (which the setting can
 *  still cancel) or Settings > About > Show (which it never does). */
let waitFor: 'start' | 'show' = 'start';
/** Dialogs already open when Show was pressed (Settings itself): those may
 *  stay under the popup. Any dialog that opens later makes it wait. */
let allowed: Element[] = [];
/** The signed-in Sync account; undefined until it is known. */
let account: MessageAccount | null | undefined;

export const newsState = {
	get items() { return items; },
	get open() { return open; },
	get loading() { return loading; }
};

/** Title and body of an item in the app's language. */
export function newsText(item: NewsItem): { title: string; body: string } {
	return localized(item, getLocale());
}

/** The Sync account changed, or is being signed out: messages read for any
 *  other sign-in go at once, unseen, whether waiting or on screen. */
export function setNewsAccount(next: MessageAccount | null): void {
	account = next;
	const left = itemsFor(items, next);
	if (left.length === items.length) return;
	items = left;
	if (items.length > 0) return;
	open = false;
	stopWaiting();
	waitFor = 'start';
	allowed = [];
}

/** The signed-in account's messages. An answer that arrives after the
 *  account changed is dropped. */
async function readMessages(unseen: boolean): Promise<AccountMessages | null> {
	const answer = await syncAccountMessages(unseen);
	return answer && (account === undefined || sameSignIn(answer.account, account)) ? answer : null;
}

async function current(): Promise<NewsItem[]> {
	const feed = await newsFetch();
	return currentNews(feed.items, { day: today(), version: __APP_VERSION__, platform: feed.platform });
}

function modals(): Element[] {
	return typeof document === 'undefined' ? [] : [...document.querySelectorAll('[aria-modal="true"]')];
}

/** Something else needs the keyboard: the vault is locked or held (the lock
 *  screen), or a password, host key, login or question dialog is open. The
 *  popup waits for all of them, so it never takes focus from one. */
function busy(): boolean {
	if (vaultState.locked || vaultState.held || isPasswordPromptOpen() || currentQuestion()) return true;
	return modals().some((el) => !allowed.includes(el));
}

function stopWaiting(): void {
	if (waitTimer) clearInterval(waitTimer);
	waitTimer = null;
}

/** Show the popup once nothing else needs the keyboard. */
function showWhenFree(): void {
	stopWaiting();
	const tryOpen = () => {
		// News turned off while the start popup waited: it never shows. The
		// organizations' messages do not depend on that setting.
		if (waitFor === 'start' && !getSettings().showNews && items.some((item) => !item.message)) {
			items = items.filter((item) => item.message);
		}
		if (items.length === 0) {
			stopWaiting();
			return true;
		}
		if (busy()) return false;
		stopWaiting();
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

/** The project's news this device has not shown yet. */
async function freshNews(): Promise<NewsItem[]> {
	if (!getSettings().showNews) return [];
	try {
		const feed = await newsFetch();
		// The setting may have been turned off while the file was read.
		if (!getSettings().showNews) return [];
		return unseenNews(feed.items, { day: today(), version: __APP_VERSION__, platform: feed.platform }, getSettings().newsSeen);
	} catch (err) {
		console.debug('News could not be read:', err);
		return [];
	}
}

async function freshMessages(): Promise<PopupItem[]> {
	try {
		const answer = await readMessages(true);
		if (!answer) return [];
		const seen = getSettings().newsSeen;
		// Shown here earlier while the server could not be reached.
		for (const message of unreportedMessages(answer, seen)) reportSeen(answer.account, message);
		return startMessages(answer, today(), seen).map((message) => messageItem(answer.account, message));
	} catch (err) {
		console.debug('Organization messages could not be read:', err);
		return [];
	}
}

/** Offline is fine: this device remembers, and tells the server next start. */
function reportSeen(from: MessageAccount, message: OrganizationMessage): void {
	syncAccountMessageSeen(from, message.id).catch((err) => console.debug('Message could not be reported as seen:', err));
}

function forAccount(list: PopupItem[]): PopupItem[] {
	return account === undefined ? list : itemsFor(list, account);
}

/** Once per launch: the organizations' messages, then the project's news.
 *  Quiet when offline or when there is nothing to show. */
export async function startupNews(): Promise<void> {
	if (startChecked) return;
	startChecked = true;
	const [messages, news] = await Promise.all([freshMessages(), freshNews()]);
	// Show was pressed meanwhile: that one wins.
	if (open || waitFor === 'show') return;
	// The account may have changed while the news was still being read.
	const list = forAccount([...messages, ...news]);
	if (list.length === 0) return;
	items = list;
	waitFor = 'start';
	allowed = [];
	showWhenFree();
}

/** Settings > About > News > Show: every current message and item, seen or not. */
export async function showAllNews(): Promise<void> {
	if (loading) return;
	loading = true;
	const already = modals();
	try {
		const [messages, news] = await Promise.allSettled([readMessages(false), current()]);
		const answer = messages.status === 'fulfilled' ? messages.value : null;
		const list = forAccount([
			...(answer ? currentMessages(answer.messages, today()).map((message) => messageItem(answer.account, message)) : []),
			...(news.status === 'fulfilled' ? news.value : [])
		]);
		if (list.length === 0) {
			if (news.status === 'rejected') throw news.reason;
			addToast(t('news.none'), 'info', 3000);
			return;
		}
		items = list;
		if (open) return;
		waitFor = 'show';
		allowed = already;
		showWhenFree();
	} catch (err) {
		addToast(t('news.failed', { error: String(err) }), 'error', 5000);
	} finally {
		loading = false;
	}
}

/** Closing marks what was on screen as shown: news on this device, a message
 *  for the whole account. Persistent messages come back at the next start. */
export function closeNews(): void {
	open = false;
	stopWaiting();
	waitFor = 'start';
	allowed = [];
	const once = items.filter((item) => !item.message?.persistent);
	const shown = once.map((item) => item.id);
	const seen = getSettings().newsSeen;
	for (const { account: from, message } of once) {
		if (from && message && !message.seen) reportSeen(from, message);
	}
	if (shown.some((id) => !seen.includes(id))) updateSetting('newsSeen', markSeen(seen, shown));
}
