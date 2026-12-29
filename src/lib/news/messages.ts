/**
 * Messages an organization's owner or admins post on the Sync server for its
 * members, shown in the news popup. Kept free of Svelte and Tauri so
 * scripts/news-test.mjs can run it.
 */
import { today, type NewsItem } from './news.ts';

/** The sign-in a message was read for. */
export interface MessageAccount {
	server: string;
	username: string;
	deviceId: string;
}

/** What `sync_account_messages` returns. */
export interface AccountMessages {
	account: MessageAccount;
	messages: OrganizationMessage[];
}

/** A current message, as the server describes it. */
export interface OrganizationMessage {
	id: string;
	organizationName: string;
	title: string;
	body: string;
	/** Shown at every start; otherwise once per account. */
	persistent: boolean;
	/** Last day shown, YYYY-MM-DD; without it, until removed. */
	until?: string;
	createdAt: string;
	/** Already shown to this account, on this or another device. */
	seen: boolean;
}

/** One entry of the popup: project news, or an organization's message. */
export interface PopupItem extends NewsItem {
	message?: OrganizationMessage;
	/** Set with `message`: whose it is. */
	account?: MessageAccount;
}

/** How a message is named in the device's list of shown items: per account,
 *  so what one account was shown never counts for another. A new sign-in of
 *  the same account keeps it. */
export function messageKey(account: MessageAccount, message: OrganizationMessage): string {
	return `org:${JSON.stringify([account.server, account.username, message.id])}`;
}

export function sameSignIn(a: MessageAccount | null, b: MessageAccount | null): boolean {
	return a === b || (!!a && !!b && a.server === b.server && a.username === b.username && a.deviceId === b.deviceId);
}

/** The popup's items without messages of any other sign-in than `account`. */
export function itemsFor(items: PopupItem[], account: MessageAccount | null): PopupItem[] {
	return items.filter((item) => !item.message || (account !== null && sameSignIn(item.account ?? null, account)));
}

/** Messages that apply today. The server already leaves out ended ones, by a
 *  day that ends later than the local one. */
export function currentMessages(messages: OrganizationMessage[], day: string): OrganizationMessage[] {
	return messages.filter((message) => !message.until || day <= message.until);
}

/** What appears at start: persistent ones always, others until this account,
 *  or this device while the server could not be told, has shown them. */
export function startMessages({ account, messages }: AccountMessages, day: string, seen: readonly string[]): OrganizationMessage[] {
	return currentMessages(messages, day).filter(
		(message) => message.persistent || (!message.seen && !seen.includes(messageKey(account, message)))
	);
}

/** Shown on this device while the server could not be told. */
export function unreportedMessages({ account, messages }: AccountMessages, seen: readonly string[]): OrganizationMessage[] {
	return messages.filter((message) => !message.persistent && !message.seen && seen.includes(messageKey(account, message)));
}

export function messageItem(account: MessageAccount, message: OrganizationMessage): PopupItem {
	const posted = new Date(message.createdAt);
	return {
		id: messageKey(account, message),
		date: today(Number.isNaN(posted.getTime()) ? new Date() : posted),
		title: message.title,
		body: message.body,
		message,
		account
	};
}
