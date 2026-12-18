// A login's password, kept as the app keeps it: the one it replaces goes
// into the item's password history. No imports, so Node tests load it.

/** How many replaced passwords an item keeps (the app's default). */
export const HISTORY = 10;

/**
 * The login after a password is typed, as the app keeps it: a new password
 * replaces the saved one, which goes in front of the item's history (each
 * password once). An empty `typed` keeps the login as it is (also a
 * password kept elsewhere, password_ref), unless `toPassword` turns a key
 * login into a password one.
 */
export function withPassword(raw: Record<string, any>, typed: string, fresh: boolean, toPassword = false): Record<string, any> {
	const out = { ...raw };
	const auth = raw.auth_method ?? { type: 'Password' };
	const before = auth.type === 'Password' ? (auth.password as string | undefined) : undefined;
	if (typed && typed !== before) {
		out.auth_method = { type: 'Password', password: typed };
		if (before && !fresh) {
			const list = [{ password: before, replaced_at: Math.floor(Date.now() / 1000) }, ...(raw.password_history ?? [])];
			const seen = new Set<string>();
			const kept = list.filter((x: { password: string }) => x.password !== typed && !seen.has(x.password) && seen.add(x.password)).slice(0, HISTORY);
			if (kept.length) out.password_history = kept;
			else delete out.password_history;
		}
	} else if (auth.type !== 'Password' && toPassword) {
		// A key login switched to a password left empty: asked on connect.
		out.auth_method = { type: 'Password' };
	} else if (!raw.auth_method) {
		out.auth_method = { type: 'Password' };
	}
	return out;
}


/** Only password logins default to the password form. Preserve desktop
 * logins in full until the user explicitly selects a different method. */
export function credentialSelection(auth?: Record<string, any>): string {
	if (!auth || auth.type === 'Password') return '';
	if (auth.type === 'Key' && auth.key_id) return auth.key_id;
	return '@kept';
}

export function withCredentialLogin(raw: Record<string, any>, selection: string, password: string, fresh: boolean): Record<string, any> {
	if (selection === '@kept') return raw;
	if (!selection) return withPassword(raw, password, fresh, true);
	const before = raw.auth_method;
	const keep = before?.type === 'Key' && before.key_id === selection && before.passphrase;
	return { ...raw, auth_method: { type: 'Key', key_id: selection, ...(keep ? { passphrase: before.passphrase } : {}) } };
}
