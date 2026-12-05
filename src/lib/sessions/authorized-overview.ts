/**
 * The authorized keys of many servers side by side: every key line found,
 * grouped by key, with the servers and files it is on. Pure, so it can be
 * tested without the app (scripts/authorized-overview-test.mjs); the reading
 * itself is in AuthorizedKeysOverview.svelte.
 */

import type { AuthorizedKeyEntry, AuthorizedKeysReport, StoredKeyInfo } from '#lib/ipc/sshkeys.js';

/** One server's read, as it goes. */
export interface ServerRead {
	/** The saved session's id. */
	id: string;
	name: string;
	/** `user@host` as the session logs in, for the list. */
	address: string;
	/** The user the session logs in as. */
	login?: string;
	/** The vault key the session logs in with, if any. */
	loginKeyId?: string;
	state: 'waiting' | 'reading' | 'done' | 'failed' | 'skipped';
	/** False when the host has no POSIX shell; set once read. */
	supported?: boolean;
	/** One per user read: the login user, or every user with a key file. */
	reports?: AuthorizedKeysReport[];
	/** Every user was asked for: read as `root` or through `sudo`, or only
	 *  the login user's own (`own`) because neither was possible. */
	via?: 'root' | 'sudo' | 'own';
	/** A translation key with why it was skipped or failed. */
	reason?: string;
	/** The server's or library's own words. */
	detail?: string;
}

/** Where a key was seen. */
export interface KeyPlace {
	serverId: string;
	/** Whose file it is. */
	user: string;
	file: string;
	line: number;
	options: string | null;
}

/** One key, as found across the servers read. */
export interface KeyGroup {
	/** The fingerprint, or the key text when it could not be parsed. */
	id: string;
	algo: string | null;
	bits: number | null;
	fingerprint: string | null;
	/** The public key (`type base64`), for copying and removing. */
	key: string | null;
	/** Every comment it carries somewhere, most used first. */
	comments: string[];
	/** The vault key it is, if any. */
	vault?: StoredKeyInfo;
	places: KeyPlace[];
	/** The servers it is on, each once, in the order read. */
	servers: string[];
	/** Each server and user it is on, once, in the order read. */
	spots: Spot[];
}

/** One user on one server. */
export interface Spot {
	serverId: string;
	user: string;
}

/** A stable key for a spot, for lists and lookups. */
export function spotKey(s: Spot): string {
	return `${s.serverId}\u0000${s.user}`;
}

/** `Ed25519`, `RSA 4096`, `ECDSA nistp384`, … */
export function algoLabel(entry: Pick<AuthorizedKeyEntry, 'algo' | 'bits'>): string {
	const a = entry.algo ?? '?';
	const base = a === 'ssh-ed25519' ? 'Ed25519' : a === 'ssh-rsa' ? 'RSA' : a === 'ssh-dss' ? 'DSA' : a.replace(/^ecdsa-sha2-/, 'ECDSA ').replace(/@openssh\.com$/, '');
	return entry.bits ? `${base} ${entry.bits}` : base;
}

/** The vault key an authorized_keys line is, by fingerprint. */
export function vaultKeyFor(entry: Pick<AuthorizedKeyEntry, 'fingerprint'>, keys: readonly StoredKeyInfo[]): StoredKeyInfo | undefined {
	return entry.fingerprint ? keys.find((k) => k.fingerprint === entry.fingerprint) : undefined;
}

/** The line as it would go into a file again: key and comment. */
export function publicLine(entry: Pick<AuthorizedKeyEntry, 'key' | 'comment'>): string | null {
	if (!entry.key) return null;
	return entry.comment ? `${entry.key} ${entry.comment}` : entry.key;
}

/** How many key lines these reports hold. */
export function entryCount(reports: readonly AuthorizedKeysReport[] | undefined): number {
	return (reports ?? []).reduce((n, r) => n + r.files.reduce((m, f) => m + f.entries.length, 0), 0);
}

/** Each user read on each server, in order: the table's columns. */
export function spotsRead(servers: readonly ServerRead[]): Spot[] {
	return servers.flatMap((s) =>
		s.state === 'done' && s.supported
			? (s.reports ?? []).map((r) => ({
					serverId: s.id,
					user: r.user ?? s.login ?? '?'
				}))
			: []
	);
}

/**
 * Every key found on these servers, once each. Keys on the most servers
 * come first, then by name; a line that names no key is left out.
 */
export function groupKeys(servers: readonly ServerRead[], vault: readonly StoredKeyInfo[]): KeyGroup[] {
	const groups = new Map<string, KeyGroup & { counts: Map<string, number> }>();
	for (const s of servers) {
		if (!s.supported) continue;
		for (const report of s.reports ?? []) {
			const user = report.user ?? s.login ?? '?';
			for (const file of report.files) {
				for (const e of file.entries) {
					const id = e.fingerprint ?? e.key;
					if (!id) continue;
					let g = groups.get(id);
					if (!g) {
						g = {
							id,
							algo: e.algo,
							bits: e.bits,
							fingerprint: e.fingerprint,
							key: e.key,
							comments: [],
							vault: vaultKeyFor(e, vault),
							places: [],
							servers: [],
							spots: [],
							counts: new Map()
						};
						groups.set(id, g);
					}
					g.places.push({
						serverId: s.id,
						user,
						file: file.path,
						line: e.line,
						options: e.options
					});
					if (!g.servers.includes(s.id)) g.servers.push(s.id);
					if (!g.spots.some((x) => x.serverId === s.id && x.user === user)) g.spots.push({ serverId: s.id, user });
					if (e.comment) g.counts.set(e.comment, (g.counts.get(e.comment) ?? 0) + 1);
				}
			}
		}
	}
	return [...groups.values()]
		.map(({ counts, ...g }) => ({
			...g,
			comments: [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([c]) => c)
		}))
		.sort((a, b) => b.servers.length - a.servers.length || keyName(a).localeCompare(keyName(b)));
}

/** What a key is called in the overview: its vault name, else its comment. */
export function keyName(g: Pick<KeyGroup, 'vault' | 'comments' | 'fingerprint' | 'id'>): string {
	return g.vault?.name ?? g.comments[0] ?? g.fingerprint ?? g.id.slice(0, 24);
}

/** Totals for the summary line. */
export function overviewCounts(
	servers: readonly ServerRead[],
	groups: readonly KeyGroup[]
): {
	read: number;
	failed: number;
	skipped: number;
	keys: number;
	foreign: number;
} {
	return {
		read: servers.filter((s) => s.state === 'done' && s.supported).length,
		failed: servers.filter((s) => s.state === 'failed' || (s.state === 'done' && !s.supported)).length,
		skipped: servers.filter((s) => s.state === 'skipped').length,
		keys: groups.length,
		foreign: groups.filter((g) => !g.vault).length
	};
}

/**
 * Whose file Remove… should start with for a key: the login user (`null`)
 * when every place is the login user's own file, else the one other user it
 * is under. Under several users, the login user: remove again for the rest.
 */
export function removeUserFor(g: Pick<KeyGroup, 'places'>, servers: readonly ServerRead[]): string | null {
	const users = [...new Set(g.places.map((p) => p.user))];
	if (users.length !== 1) return null;
	const u = users[0];
	const own = g.places.every((p) => servers.find((s) => s.id === p.serverId)?.login === u);
	return own ? null : u;
}
