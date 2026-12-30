import { invoke } from '@tauri-apps/api/core';
import type { NewsFeed } from '#lib/news/news.js';

/** news.json from the ReacherCM-Registry repository (a plain GET, nothing sent). */
export async function newsFetch(): Promise<NewsFeed> {
	return invoke<NewsFeed>('news_fetch');
}
