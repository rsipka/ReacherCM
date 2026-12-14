// `#lib/ipc/sessions.js` in the web app. The server management page saves
// the maker's logo on its session; the web app leaves that to the app
// (failing here is fine: the page only tries).
export type { SessionConfig } from '#lib/ipc/sessions.js';

export async function sessionGet(_id: string): Promise<never> {
	throw new Error('not in the web app');
}

export async function sessionUpdate(_session: unknown): Promise<never> {
	throw new Error('not in the web app');
}
