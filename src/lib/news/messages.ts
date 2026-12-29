/**
 * Messages an organization's owner or admins post on the Sync server for its
 * members, shown in the news popup. Kept free of Svelte and Tauri so
 * scripts/news-test.mjs can run it.
 */
import { today, type NewsItem } from './news.ts';

/** A current message, as `sync_account_messages` returns it. */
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
}

/** How a message is named in the device's list of shown items. */
export function messageKey(message: OrganizationMessage): string {
	return `org:${message.id}`;
}

/** Messages that apply today. The server already leaves out ended ones, by a
 *  day that ends later than the local one. */
export function currentMessages(messages: OrganizationMessage[], day: string): OrganizationMessage[] {
	return messages.filter((message) => !message.until || day <= message.until);
}

/** What appears at start: persistent ones always, others until this account,
 *  or this device while the server could not be told, has shown them. */
export function startMessages(messages: OrganizationMessage[], day: string, seen: readonly string[]): OrganizationMessage[] {
	return currentMessages(messages, day).filter(
		(message) => message.persistent || (!message.seen && !seen.includes(messageKey(message)))
	);
}

/** Shown on this device while the server could not be told. */
export function unreportedMessages(messages: OrganizationMessage[], seen: readonly string[]): OrganizationMessage[] {
	return messages.filter((message) => !message.persistent && !message.seen && seen.includes(messageKey(message)));
}

export function messageItem(message: OrganizationMessage): PopupItem {
	const posted = new Date(message.createdAt);
	return {
		id: messageKey(message),
		date: today(Number.isNaN(posted.getTime()) ? new Date() : posted),
		title: message.title,
		body: message.body,
		message
	};
}
