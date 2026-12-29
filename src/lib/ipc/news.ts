import { invoke } from '@tauri-apps/api/core';
import type { NewsFeed } from '#lib/news/news.js';
import type { OrganizationMessage } from '#lib/news/messages.js';

/** news.json from the ReacherCM-Registry repository (a plain GET, nothing sent). */
export async function newsFetch(): Promise<NewsFeed> {
	return invoke<NewsFeed>('news_fetch');
}

/** Messages from the organizations of the signed-in Sync account; empty when
 *  signed out or when the server has none. */
export async function syncAccountMessages(): Promise<OrganizationMessage[]> {
	return (await invoke<OrganizationMessage[] | null>('sync_account_messages')) ?? [];
}

/** Tell the server this account has been shown a message. */
export async function syncAccountMessageSeen(id: string): Promise<void> {
	await invoke('sync_account_message_seen', { id });
}
