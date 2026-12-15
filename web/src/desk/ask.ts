// `#lib/state/ask.svelte.js` in the web app: the app's own yes/no dialog is
// mounted by its layout; the web app asks with the browser's.
export async function ask(message: string, _options: Record<string, unknown> = {}): Promise<boolean> {
	return confirm(message);
}
