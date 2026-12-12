import { invoke } from '@tauri-apps/api/core';

/**
 * A private key imported into the vault. Never carries key material — the
 * only thing that reads a stored private key is the connect command, inside
 * Rust.
 */
export interface StoredKeyInfo {
	id: string;
	name: string;
	/** `ssh-ed25519`, `ssh-rsa`, … as the key declares itself. */
	algo: string | null;
	/** The SHA-256 fingerprint OpenSSH would print. */
	fingerprint: string | null;
	/** Whether the key material is passphrase-protected. */
	encrypted: boolean;
	/** Whether a passphrase is saved with it. */
	hasPassphrase: boolean;
	publicKey: string | null;
	createdAt: number;
	/** `generated` here or `imported`. */
	origin: 'generated' | 'imported';
	/** Which devices hold it: every device (`all`, synced), only this one, or selected ones. */
	scope: KeyScope;
	/** For `selected`: the ids of the devices it is sealed for. */
	devices: string[];
	/** False for a key sealed for other devices only: listed, not usable here. */
	available: boolean;
	tags?: string[];
}

export type KeyScope = 'all' | 'device' | 'selected';

/** One of this person's devices, as keys can be sealed for it. */
export interface KeyDevice {
	deviceId: string;
	label: string;
	platform: string;
	/** The device this window runs on. */
	current: boolean;
}

/** Every device that announced itself (this one included). */
export async function sshKeyDevices(): Promise<KeyDevice[]> {
	return invoke<KeyDevice[]>('ssh_key_devices');
}

/** Stop offering keys to a device. */
export async function sshKeyForgetDevice(deviceId: string): Promise<void> {
	return invoke('ssh_key_forget_device', { deviceId });
}
export type KeyKind = 'ed25519' | 'p384' | 'p521' | 'rsa4096';

/**
 * Import a key from pasted text or from a file. A file is read in Rust, so
 * key material never passes through the frontend.
 */
export async function sshKeyImport(params: {
	name: string;
	privateKey?: string;
	path?: string;
	passphrase?: string;
	publicKey?: string;
	scope?: KeyScope;
	devices?: string[];
}): Promise<StoredKeyInfo> {
	return invoke<StoredKeyInfo>('ssh_key_import', {
		name: params.name,
		privateKey: params.privateKey || null,
		path: params.path || null,
		passphrase: params.passphrase || null,
		publicKey: params.publicKey || null,
		scope: params.scope ?? null,
		devices: params.devices ?? null
	});
}

export async function sshKeyList(): Promise<StoredKeyInfo[]> {
	return invoke<StoredKeyInfo[]>('ssh_key_list');
}

export async function sshKeySetTags(id: string, tags: string[]): Promise<string[]> {
	return invoke<string[]>('ssh_key_set_tags', { id, tags });
}

export async function sshKeyUpdate(params: {
	id: string;
	name?: string;
	passphrase?: string;
	clearPassphrase?: boolean;
}): Promise<StoredKeyInfo> {
	return invoke<StoredKeyInfo>('ssh_key_update', {
		id: params.id,
		name: params.name ?? null,
		passphrase: params.passphrase || null,
		clearPassphrase: params.clearPassphrase ?? false
	});
}

export async function sshKeyDelete(id: string): Promise<void> {
	return invoke('ssh_key_delete', { id });
}

/** The public half, for pasting into a server's `authorized_keys`. */
export async function sshKeyPublic(id: string): Promise<string | null> {
	return invoke<string | null>('ssh_key_public', { id });
}

/**
 * Make a new key pair from the operating system's random source, in Rust.
 * The private key never comes back here.
 */
export async function sshKeyGenerate(params: {
	name: string;
	kind: KeyKind;
	comment?: string;
	passphrase?: string;
	savePassphrase?: boolean;
	scope: KeyScope;
	devices?: string[];
}): Promise<StoredKeyInfo> {
	return invoke<StoredKeyInfo>('ssh_key_generate', {
		name: params.name,
		kind: params.kind,
		comment: params.comment || null,
		passphrase: params.passphrase || null,
		savePassphrase: params.savePassphrase ?? false,
		scope: params.scope,
		devices: params.devices ?? null
	});
}

/** Change which devices get a key. `devices` is for `selected`. */
export async function sshKeySetScope(id: string, scope: KeyScope, devices?: string[]): Promise<StoredKeyInfo> {
	return invoke<StoredKeyInfo>('ssh_key_set_scope', { id, scope, devices: devices ?? null });
}

/** Write a key to a file; a private key only ever encrypted with `passphrase`. */
export async function sshKeyExport(params: { id: string; path: string; private: boolean; passphrase?: string }): Promise<void> {
	return invoke('ssh_key_export', {
		id: params.id,
		path: params.path,
		private: params.private,
		passphrase: params.passphrase || null
	});
}

export interface AuthorizedKeyEntry {
	line: number;
	options: string | null;
	algo: string | null;
	fingerprint: string | null;
	bits: number | null;
	comment: string | null;
	key: string | null;
	warnings: string[];
}

export interface AuthorizedKeyFile {
	path: string;
	mode: string | null;
	exists: boolean;
	readable: boolean;
	entries: AuthorizedKeyEntry[];
	warnings: string[];
}

export interface AuthorizedKeysReport {
	/** False when the host has no POSIX shell (Windows, RouterOS): not read. */
	supported: boolean;
	user: string | null;
	source: 'sshd-T' | 'config' | 'default' | null;
	keysCommand: string | null;
	files: AuthorizedKeyFile[];
	warnings: string[];
}

/** Read `authorized_keys` over an open SSH connection. Changes nothing. */
export async function sshAuthorizedKeysRead(connectionId: string): Promise<AuthorizedKeysReport> {
	return invoke<AuthorizedKeysReport>('ssh_authorized_keys_read', { connectionId });
}

/** Every user's keys on a server, read as root. */
export interface AllUsersReport {
	/** False when the host has no POSIX shell: not read. */
	supported: boolean;
	/** `root` (logged in as root) or `sudo`; null when neither works. */
	via: 'root' | 'sudo' | null;
	/** One report per user with a key file. */
	users: AuthorizedKeysReport[];
}

/** Read every user's `authorized_keys` as root (or through `sudo -n`). Changes nothing. */
export async function sshAuthorizedKeysReadAll(connectionId: string): Promise<AllUsersReport> {
	return invoke<AllUsersReport>('ssh_authorized_keys_read_all', { connectionId });
}

/** What answers a deploy on the far side. */
export type DeployPlatform = 'posix' | 'windows' | 'mikrotik';

/** Where a deployed key goes. */
export type DeployTarget =
	| { kind: 'login' }
	| { kind: 'user'; name: string }
	| { kind: 'path'; path: string }
	| { kind: 'windowsAdmin' };

export interface DeployOutcome {
	status: 'added' | 'present' | 'removed' | 'absent' | 'undone' | 'failed';
	/** Why it failed: no_sudo, sudo_password, no_user, mkdir, backup, write, undo, not_posix, routeros, no_answer. */
	code: string | null;
	detail: string;
	file: string | null;
	backup: string | null;
}

export type DeployAction = 'add' | 'remove' | 'comment' | 'undo' | 'restore' | 'dropbackup';

/** Change a server's authorized keys over an open connection. The key is a
 *  vault key (`keyId`) or a public line seen on a server (`publicKey`). */
export async function sshKeyDeploy(params: {
	connectionId: string;
	keyId?: string | null;
	publicKey?: string | null;
	platform: DeployPlatform;
	target: DeployTarget;
	loginUser: string;
	action: DeployAction;
	backup?: string | null;
}): Promise<DeployOutcome> {
	return invoke<DeployOutcome>('ssh_key_deploy', {
		connectionId: params.connectionId,
		keyId: params.keyId ?? null,
		publicKey: params.keyId ? null : (params.publicKey ?? null),
		platform: params.platform,
		target: params.target,
		loginUser: params.loginUser,
		action: params.action,
		backup: params.backup ?? null
	});
}
