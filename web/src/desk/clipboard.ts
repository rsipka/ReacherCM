// `@tauri-apps/plugin-clipboard-manager` in the web app: the page's clipboard.
export async function writeText(text: string): Promise<void> {
	await navigator.clipboard.writeText(text);
}
