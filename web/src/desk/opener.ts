// `@tauri-apps/plugin-opener` in the web app: a new browser tab.
export async function openUrl(url: string): Promise<void> {
	if (!/^https?:\/\//i.test(url)) throw new Error('Not a web address');
	window.open(url, '_blank', 'noopener,noreferrer');
}
