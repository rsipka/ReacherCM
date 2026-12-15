// `#lib/sessions/bmc-console.js` in the web app: the app's own, except that
// the console a controller last opened is remembered for its saved session,
// not for the page's tab (see lib/https.ts tabKey).
import * as app from '../../../src/lib/sessions/bmc-console';
import { savedSessionId } from '../lib/https';

export { BMC_SSH_PORT, BMC_VNC_PORT, bmcConsoleSession, bmcVncSession } from '../../../src/lib/sessions/bmc-console';

export function rememberedConsole(sessionId: string): ReturnType<typeof app.rememberedConsole> {
	return app.rememberedConsole(savedSessionId(sessionId));
}

export function rememberConsole(sessionId: string, port: number, command: string): void {
	app.rememberConsole(savedSessionId(sessionId), port, command);
}
