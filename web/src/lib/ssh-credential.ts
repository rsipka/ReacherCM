/** What `auth_method.key_id` names for "My default key". */
export const DEFAULT_KEY = '@default';

/** A session's or folder's `credential_id`: each person's own login. */
const PERSONAL_LOGIN = 'personal';
/** A session's `credential_id`: its own login, even in a folder with one. */
const OWN_LOGIN = 'own';

/**
 * The saved credential that applies, as the app picks it: the one the
 * session names, else the nearest folder's; "personal" means the reader's
 * own choice (kept in their personal vault), "own" the session's own login.
 */
export function appliedCredential(
	session: Record<string, any>,
	credentials: Map<string, Record<string, any>>,
	folders?: Map<string, Record<string, any>>
): { credential?: Record<string, any>; auth?: Record<string, any> } {
	let id: string | null = null;
	let folderId: string | null = null;
	const linked = typeof session.credential_id === 'string' ? session.credential_id : '';
	if (linked) {
		if (linked === OWN_LOGIN) return {};
		id = linked;
	} else if (folders) {
		const seen = new Set<string>();
		let current: string | null = typeof session.folder_id === 'string' && session.folder_id ? session.folder_id : null;
		while (current && !seen.has(current)) {
			seen.add(current);
			const folder = folders.get(current);
			if (!folder) break;
			if (typeof folder.credential_id === 'string' && folder.credential_id) {
				id = folder.credential_id;
				folderId = current;
				break;
			}
			current = typeof folder.parent_id === 'string' ? folder.parent_id : null;
		}
	}
	if (!id) return {};
	if (id !== PERSONAL_LOGIN) return { credential: credentials.get(id) };
	// Filed under the folder that asked, else the session, else (a jump
	// host, which has no id) its host and port.
	const target =
		folderId ?? (typeof session.id === 'string' && session.id ? session.id : `jump:${String(session.host ?? '').trim().toLowerCase()}:${Number(session.port) || 22}`);
	const choice = savedLogins.choices.get(target);
	if (!choice) return {};
	if (choice === DEFAULT_KEY) return { auth: { type: 'Key', key_id: DEFAULT_KEY } };
	return { credential: savedLogins.personal.get(choice) };
}

/** The reader's own logins: their personal vault's credentials and their
 *  choices for sessions and folders that ask for each person's own. */
const savedLogins: { personal: Map<string, Record<string, any>>; choices: Map<string, string> } = {
	personal: new Map(),
	choices: new Map()
};

/** Keep the reader's own logins while unlocked (empty on lock). */
export function setPersonalLogins(personal: Map<string, Record<string, any>>, choices: Map<string, string>) {
	savedLogins.personal = personal;
	savedLogins.choices = choices;
}
