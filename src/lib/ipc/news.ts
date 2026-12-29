import { invoke } from '@tauri-apps/api/core';
import type { NewsFeed } from '#lib/news/news.js';
import type { AccountMessages, MessageAccount } from '#lib/news/messages.js';

/** news.json from the ReacherCM-Registry repository (a plain GET, nothing sent). */
export async function newsFetch(): Promise<NewsFeed> {
	return invoke<NewsFeed>('news_fetch');
}

/** Messages from the organizations of the signed-in Sync account; null when
 *  signed out. `unseen` leaves out one-time messages the account has been
 *  shown. */
export async function syncAccountMessages(unseen: boolean): Promise<AccountMessages | null> {
	return invoke<AccountMessages | null>('sync_account_messages', { unseen });
}

/** Tell the server that `account` has been shown a message. Fails when it is
 *  no longer the signed-in one. */
export async function syncAccountMessageSeen(account: MessageAccount, id: string): Promise<void> {
	await invoke('sync_account_message_seen', { account, id });
}
