/**
 * Saved sessions as inventory hosts.
 *
 * Reach already knows, for every saved session, what an inventory entry
 * needs: address, port, user, the key, the bastion in front of it. No other
 * Ansible GUI can offer this, because none of them are also the SSH
 * client. What it will not do is copy a password into an inventory file —
 * a password session becomes a host with no credential and a note saying
 * so; Ansible asks for it, or a key replaces it.
 */
import type { SessionConfig } from '#lib/ipc/sessions.js';
import type { InvHost, Inventory } from './inventory.js';

/** Inventory names are words: letters, digits, `_`, `-`, `.`. */
export function inventoryName(raw: string): string {
	const cleaned = raw
		.trim()
		.replace(/[^A-Za-z0-9_.-]+/g, '-')
		.replace(/^-+|-+$/g, '')
		.replace(/-{2,}/g, '-');
	return cleaned || 'host';
}

/** A name not already taken, by suffixing `-2`, `-3`, … */
export function uniqueName(base: string, taken: Set<string>): string {
	if (!taken.has(base)) return base;
	for (let i = 2; ; i++) {
		const candidate = `${base}-${i}`;
		if (!taken.has(candidate)) return candidate;
	}
}

/** Group names are identifiers in Ansible: letters, digits and `_`. */
export function groupName(raw: string): string {
	let g = raw.trim().replace(/[^A-Za-z0-9_]+/g, '_').replace(/^_+|_+$/g, '');
	if (/^[0-9]/.test(g)) g = `g_${g}`;
	return g || 'group';
}

export interface ConvertedHost {
	host: InvHost;
	groups: string[];
	/** Why the entry is incomplete, when it is. */
	note: string | null;
}

/**
 * One session → one host. `taken` holds the names already used.
 * Tags become groups; a key becomes `ansible_ssh_private_key_file`; the
 * first jump hop becomes a `ProxyJump` in `ansible_ssh_common_args`.
 */
export function hostFromSession(session: SessionConfig, taken: Set<string>): ConvertedHost {
	const name = uniqueName(inventoryName(session.name || session.host), taken);
	const vars: Record<string, string> = {};
	let note: string | null = null;

	if (session.host) vars.ansible_host = session.host;
	if (session.port && session.port !== 22) vars.ansible_port = String(session.port);
	if (session.username) vars.ansible_user = session.username;

	switch (session.auth_method?.type) {
		case 'Key':
			if (session.auth_method.path) vars.ansible_ssh_private_key_file = session.auth_method.path;
			break;
		case 'Password':
			note = 'password';
			break;
		default:
			break;
	}

	const hop = session.jump_chain?.[0];
	if (hop) {
		const port = hop.port && hop.port !== 22 ? `:${hop.port}` : '';
		vars.ansible_ssh_common_args = `-o ProxyJump=${hop.username}@${hop.host}${port}`;
	}

	return {
		host: { name, vars },
		groups: (session.tags ?? []).map(groupName).filter((g, i, a) => a.indexOf(g) === i),
		note
	};
}

/** True when the inventory already has this session's address and user. */
export function alreadyInInventory(session: SessionConfig, inv: Inventory): boolean {
	return inv.hosts.some(
		(h) =>
			(h.vars.ansible_host ?? h.name) === session.host &&
			(h.vars.ansible_user ?? '') === (session.username ?? '') &&
			Number(h.vars.ansible_port ?? 22) === (session.port ?? 22)
	);
}

/** The inventory with these sessions added as hosts, in their tag groups. */
export function addSessions(inv: Inventory, sessions: SessionConfig[]): Inventory {
	const next: Inventory = structuredClone(inv);
	const taken = new Set(next.hosts.map((h) => h.name));
	for (const s of sessions) {
		const c = hostFromSession(s, taken);
		taken.add(c.host.name);
		next.hosts.push(c.host);
		for (const g of c.groups) {
			let group = next.groups.find((x) => x.name === g);
			if (!group) {
				group = { name: g, hosts: [], children: [], vars: {} };
				next.groups.push(group);
			}
			group.hosts.push(c.host.name);
		}
	}
	return next;
}
