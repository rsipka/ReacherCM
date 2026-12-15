// "Unlock credential keys at start" (the app's synced setting, Settings >
// Security): right after the vault opens, the page asks once for the
// passphrase of each passphrase-protected key that saved credentials log in
// with, and keeps it in this page's memory, so connecting does not ask
// again. A passphrase typed at a connect is kept the same way. Nothing is
// written anywhere: the passphrases go when the page locks, when the
// setting is turned off and when the page closes. As in the app, keys that
// only sessions use directly are not asked for up front.

import { keyState, wasm } from './ssh';

/** Kept passphrases by key text (line ends and byte order mark ignored). */
const kept = new Map<string, string>();
let enabled = false;

function textOf(key: string): string {
	return key.replace(/^﻿/, '').replace(/\r\n/g, '\n').trim();
}

/** Follow the setting: off forgets what was kept. */
export function setKeysUnlockEnabled(on: boolean): void {
	enabled = on;
	if (!on) kept.clear();
}

/** Forget every kept passphrase (the page locked). */
export function forgetPassphrases(): void {
	kept.clear();
}

/** The kept passphrase for this key, if any. */
export function keptPassphrase(key: string): string | undefined {
	return kept.get(textOf(key));
}

/** Keep a passphrase that opened this key (setting on only). */
export function keepPassphrase(key: string, passphrase: string | undefined): void {
	if (enabled && passphrase && keyState(key, passphrase) === 'open') kept.set(textOf(key), passphrase);
}

/** Whether `passphrase` opens the key. */
export function opens(key: string, passphrase: string): boolean {
	return keyState(key, passphrase) === 'open';
}

/** A passphrase-protected key that saved credentials log in with. */
export interface LockedKey {
	key: string;
	/** Its name in the vault's SSH keys, or the credential's when it carries its own. */
	label: string;
	/** The credentials that use it, by name. */
	usedBy: string[];
}

/**
 * The keys to ask for: each once, whichever credentials use it. A key is
 * left out when it needs no passphrase, when one is kept already, or when
 * any credential using it carries a passphrase that opens it (that one is
 * then kept for the others too), so the credentials' order does not matter.
 * `credentials` are the open vaults' saved credentials (the reader's own
 * included); `keys` the imported SSH keys by id.
 */
export async function lockedKeys(
	credentials: Iterable<Record<string, any>>,
	keys: Map<string, { name?: string; private_key: string; passphrase?: string }>,
	defaultKey: string | null
): Promise<LockedKey[]> {
	await wasm();
	// Every credential's key first, grouped by key text.
	const groups = new Map<string, { key: string; label: string; usedBy: string[]; given: string[] }>();
	for (const c of credentials) {
		const auth = c?.auth_method;
		if (auth?.type !== 'Key' || auth.passphrase_ref) continue;
		let key = '';
		let label = '';
		let stored = '';
		if (typeof auth.key_content === 'string' && auth.key_content) {
			key = auth.key_content;
			label = String(c.name ?? '');
		} else {
			const id = auth.key_id === '@default' ? defaultKey : auth.key_id;
			const saved = id ? keys.get(id) : undefined;
			if (!saved?.private_key) continue;
			key = saved.private_key;
			label = saved.name || String(c.name ?? '');
			stored = saved.passphrase ?? '';
		}
		const given = (typeof auth.passphrase === 'string' && auth.passphrase) || stored;
		const text = textOf(key);
		let group = groups.get(text);
		if (!group) groups.set(text, (group = { key, label, usedBy: [], given: [] }));
		group.usedBy.push(String(c.name ?? ''));
		if (given) group.given.push(given);
	}
	// Then each key once.
	const out: LockedKey[] = [];
	for (const [text, group] of groups) {
		if (kept.has(text) || keyState(group.key) !== 'locked') continue;
		const opener = group.given.find((p) => opens(group.key, p));
		if (opener) {
			keepPassphrase(group.key, opener);
			continue;
		}
		out.push({ key: group.key, label: group.label, usedBy: group.usedBy });
	}
	return out;
}
