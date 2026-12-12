/**
 * Saved passwords, passphrases and private keys never reach the window: the
 * backend sends a handle in their place (`src-tauri/src/secret_handles.rs`).
 * The window passes a handle on where it passed the secret before, into a
 * connect or back into a save, and the backend puts the secret back.
 *
 * Only `revealSecret` brings one here, when the person asks to see it.
 */
import { invoke } from '@tauri-apps/api/core';

const PREFIX = 'rcm-secret:';
const HANDLE = /^rcm-secret:[0-9a-f]{32}$/i;

/** Whether `value` stands in for a saved secret. */
export function isSecretHandle(value: unknown): value is string {
	return typeof value === 'string' && value.startsWith(PREFIX) && HANDLE.test(value);
}

/** The secret behind a handle, for an editor's "show"; anything else as it is. */
export async function revealSecret(value: string): Promise<string> {
	if (!isSecretHandle(value)) return value;
	return invoke<string>('secret_reveal', { handle: value });
}

/** Which of `values` hold the same secret, without any secret coming here:
 *  for each, the index of the first value equal to it. */
export async function secretGroups(values: string[]): Promise<number[]> {
	return invoke<number[]>('secret_groups', { values });
}
