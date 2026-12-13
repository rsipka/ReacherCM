/**
 * Comparing saved sessions side by side (the session list's Compare for
 * several selected sessions). Every setting of every session is turned
 * into one line of text per row; a row whose texts are not all the same
 * differs. Secrets (passwords, passphrases, tokens, client keys and hidden
 * custom fields) are marked, so the view masks them until asked.
 *
 * Pure: names of folders, vaults, credentials and the like come from the
 * caller through `CompareNames`, and labels through `tr`.
 */

import type { SessionConfig } from '#lib/ipc/sessions.js';

/** A saved secret's stand-in, as the backend sends it (see #lib/ipc/secret-handles). */
const HANDLE = /^rcm-secret:[0-9a-f]{32}$/i;

export function isHandle(value: unknown): value is string {
	return typeof value === 'string' && HANDLE.test(value);
}

/** Every secret handle in these sessions, each once. */
export function handlesIn(sessions: readonly SessionConfig[]): string[] {
	const out = new Set<string>();
	const walk = (v: unknown): void => {
		if (isHandle(v)) out.add(v);
		else if (Array.isArray(v)) v.forEach(walk);
		else if (v && typeof v === 'object') Object.values(v).forEach(walk);
	};
	sessions.forEach(walk);
	return [...out];
}

/**
 * The sessions with each handle swapped for the first handle of the same
 * secret (`same`: handle → that handle), so equal passwords compare equal.
 * Each session's handle is made from its own id, so two sessions with the
 * same password never have the same handle.
 */
export function withSameHandles(sessions: readonly SessionConfig[], same: ReadonlyMap<string, string>): SessionConfig[] {
	if (!same.size) return [...sessions];
	const swap = (v: unknown): unknown => {
		if (isHandle(v)) return same.get(v) ?? v;
		if (Array.isArray(v)) return v.map(swap);
		if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, swap(x)]));
		return v;
	};
	return sessions.map((s) => swap(s) as SessionConfig);
}

export interface CompareCell {
	/** What the session has, as text; null when it has nothing there. */
	text: string | null;
}

export interface CompareRow {
	/** The setting's path, e.g. `rdp.resolution` or `jump_chain[0].host`. */
	key: string;
	label: string;
	/** One per session, in the sessions' order. */
	cells: CompareCell[];
	/** Not every session has the same value (an unset one counts). */
	differs: boolean;
	/** Masked until the user reveals secrets. */
	secret: boolean;
}

/** Turns stored ids into names; each returns undefined when unknown. */
export interface CompareNames {
	folder?: (id: string) => string | undefined;
	vault?: (id: string) => string | undefined;
	credential?: (id: string) => string | undefined;
	session?: (id: string) => string | undefined;
	wireguard?: (id: string) => string | undefined;
	theme?: (id: string) => string | undefined;
	key?: (id: string) => string | undefined;
	provider?: (id: string) => string | undefined;
}

/** A translation lookup: the text for an i18n key, or undefined if none. */
export type Translate = (key: string) => string | undefined;

/** Never compared: ids, list order and read-only copies. */
const SKIP = new Set(['id', 'order', 'credential', 'os_manual', 'approvals', 'trusted']);

/** Settings that hold a secret, by their last path part. */
const SECRET = /(^|_)(password|passphrase|secret|psk|token)$|^client_key$/;

/** Rows shown first, in this order; the rest follow as the sessions have them. */
const FIRST = [
	'kind', 'host', 'port', 'username', 'auth_method.type', 'auth_method.password',
	'auth_method.password_ref', 'auth_method.path', 'auth_method.key_id', 'auth_method.passphrase',
	'auth_method.passphrase_ref', 'credential_id', 'domain', 'vault_id', 'folder_id', 'tags', 'favorite'
];

/** Labels by path (indexes dropped) → i18n key. */
const LABELS: Record<string, string> = {
	name: 'session.name',
	kind: 'session.protocol',
	host: 'session.host',
	port: 'session.port',
	username: 'session.username',
	'auth_method.type': 'session.auth_method',
	'auth_method.password': 'session.password',
	'auth_method.password_ref': 'session.password',
	'auth_method.path': 'session.key_path',
	'auth_method.key_id': 'session.key_source_imported',
	'auth_method.passphrase': 'compare.passphrase',
	'auth_method.passphrase_ref': 'compare.passphrase',
	credential_id: 'compare.credential',
	domain: 'bulk.domain',
	vault_id: 'compare.vault',
	folder_id: 'session.folder',
	tags: 'session.tags',
	favorite: 'session.favorite',
	detected_os: 'session.os_icon',
	notes: 'session.notes',
	shell: 'bulk.shell',
	jump_chain: 'session.jump_host',
	proxy: 'bulk.proxy',
	route: 'session.vnc_via',
	via_session_id: 'session.vnc_via',
	wireguard_id: 'compare.wireguard',
	custom_fields: 'session.custom_fields',
	terminal_theme: 'compare.terminal_theme',
	monitoring: 'session.monitoring',
	host_keys: 'compare.host_keys',
	share_path: 'session.rdp_share_folder',
	rdp_clipboard: 'session.rdp_clipboard',
	rdp_use_freerdp: 'session.rdp_client',
	rdp_forward_lock_keys: 'session.rdp_forward_lock_keys',
	wsl_distro: 'session.wsl_distro',
	try_agent_keys: 'bulk.agent_keys',
	files: 'bulk.opens',
	rdp: 'session.protocol_rdp_short',
	'rdp.resolution': 'session.rdp_resolution',
	'rdp.scale': 'session.rdp_scale',
	'rdp.color_depth': 'session.rdp_colors',
	'rdp.keyboard_layout': 'session.rdp_keyboard',
	'rdp.sound': 'session.rdp_sound',
	'rdp.audio_quality': 'session.rdp_audio_quality',
	'rdp.performance': 'session.rdp_performance',
	'rdp.compression': 'session.rdp_compression',
	'rdp.keepalive': 'session.rdp_keepalive',
	'rdp.jiggler': 'session.rdp_jiggler',
	'rdp.program': 'session.rdp_app_program',
	'rdp.work_dir': 'session.rdp_program_dir',
	'rdp.app_args': 'session.rdp_app_args',
	'rdp.app_windows': 'session.rdp_app_windows',
	'rdp.files_port': 'session.rdp_files_port',
	'rdp.all_drives': 'session.rdp_share_all_drives',
	'rdp.auth': 'session.rdp_auth',
	'rdp.kdc': 'session.rdp_kdc',
	'rdp.gateway': 'bulk.gateway',
	'rdp.gateway_user': 'session.rdp_gateway_user',
	'rdp.gateway_password': 'session.rdp_gateway_password',
	telnet: 'session.protocol_telnet',
	serial: 'session.protocol_serial',
	vnc: 'session.protocol_vnc',
	spice: 'session.protocol_spice',
	web: 'session.protocol_web',
	ftp: 'session.protocol_ftp',
	mqtt: 'session.protocol_mqtt',
	terminal: 'bulk.ssh_terminal',
	'terminal.term_type': 'session.term_type',
	'terminal.encoding': 'session.encoding',
	auth_method_part: 'session.auth_method',
	username_part: 'session.username',
	host_part: 'session.host',
	port_part: 'session.port',
	password_part: 'session.password'
};

/** "audio_quality" → "Audio quality". */
export function humanize(part: string): string {
	const s = part.replace(/_/g, ' ').trim();
	return s ? s[0].toUpperCase() + s.slice(1) : part;
}

/** The label of a path such as `jump_chain[1].auth_method.type`. */
export function labelFor(path: string, tr: Translate): string {
	const exact = LABELS[path.replace(/\[\d+\]/g, '')];
	if (exact && !/\[\d+\]/.test(path)) {
		const text = tr(exact);
		if (text) return text;
	}
	// Built from its parts: "Jump host 2 › Host".
	const parts = path.split('.');
	const out: string[] = [];
	let prefix = '';
	for (const raw of parts) {
		const m = /^(.*?)(?:\[(\d+)\])?$/.exec(raw)!;
		const name = m[1];
		const index = m[2] !== undefined ? Number(m[2]) + 1 : null;
		const whole = prefix ? `${prefix}.${name}` : name;
		const key = LABELS[whole] ?? (prefix ? LABELS[`${name}_part`] ?? LABELS[name] : undefined);
		let text = (key && tr(key)) || humanize(name);
		if (index !== null) text += ` ${index}`;
		out.push(text);
		prefix = whole;
	}
	return out.join(' › ');
}

interface Ctx {
	tr: Translate;
	names: CompareNames;
}

function yesNo(v: boolean, tr: Translate): string {
	return (v ? tr('common.yes') : tr('common.no')) ?? String(v);
}

function isSecretRef(v: unknown): v is { provider: string; entry_id: string; label?: string | null } {
	return !!v && typeof v === 'object' && 'provider' in v && 'entry_id' in v;
}

function refText(v: { provider: string; entry_id: string; label?: string | null }, ctx: Ctx): string {
	const provider = ctx.names.provider?.(v.provider) ?? v.provider;
	return `${provider}: ${v.label || v.entry_id}`;
}

function named(id: string, look: ((id: string) => string | undefined) | undefined): string {
	return look?.(id) ?? id;
}

/** A top-level id field shown by the name of what it points at. */
function idText(key: string, id: string, ctx: Ctx): string | null {
	const n = ctx.names;
	switch (key) {
		case 'folder_id': return named(id, n.folder);
		case 'vault_id': return named(id, n.vault);
		case 'credential_id': return named(id, n.credential);
		case 'via_session_id': return named(id, n.session);
		case 'wireguard_id': return named(id, n.wireguard);
		case 'terminal_theme': return named(id, n.theme);
		case 'key_id': return named(id, n.key);
		case 'session_id': return named(id, n.session);
		default: return null;
	}
}

/** Puts every setting of a value under `path` into `out`, as text. */
function flatten(value: unknown, path: string, out: Map<string, string>, ctx: Ctx): void {
	if (value === null || value === undefined || value === '') return;
	const last = path.split('.').pop()!.replace(/\[\d+\]$/, '');
	if (SKIP.has(last)) return;
	if (typeof value === 'boolean') {
		out.set(path, yesNo(value, ctx.tr));
		return;
	}
	if (typeof value === 'number') {
		out.set(path, String(value));
		return;
	}
	if (typeof value === 'string') {
		out.set(path, idText(last, value, ctx) ?? value);
		return;
	}
	if (isSecretRef(value)) {
		out.set(path, refText(value, ctx));
		return;
	}
	if (Array.isArray(value)) {
		if (value.length === 0) return;
		// Fingerprints and saved keys: how many, the values mean little side by side.
		if (last === 'certs' || last === 'host_keys') {
			out.set(path, String(value.length));
			return;
		}
		if (value.every((v) => typeof v !== 'object' || v === null)) {
			out.set(path, value.filter((v) => v !== null && v !== '').map(String).join(', '));
			return;
		}
		value.forEach((v, i) => flatten(v, `${path}[${i}]`, out, ctx));
		return;
	}
	if (typeof value === 'object') {
		for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
			flatten(v, path ? `${path}.${k}` : k, out, ctx);
		}
	}
}

/** Every setting of one session, by path, as text. */
export function sessionSettings(s: SessionConfig, tr: Translate, names: CompareNames = {}): Map<string, string> {
	const ctx: Ctx = { tr, names };
	const out = new Map<string, string>();
	for (const [key, value] of Object.entries(s as unknown as Record<string, unknown>)) {
		if (SKIP.has(key)) continue;
		// The column headers carry the name.
		if (key === 'kind' || key === 'name') continue;
		if (key === 'tags') {
			const tags = [...((value as string[] | undefined) ?? [])].sort((a, b) => a.localeCompare(b));
			if (tags.length) out.set('tags', tags.join(', '));
			continue;
		}
		if (key === 'custom_fields') {
			for (const f of (value as { name: string; value: string }[] | null) ?? []) {
				if (f?.name) out.set(`custom_fields:${f.name}`, f.value ?? '');
			}
			continue;
		}
		if (key === 'auth_method' && value && typeof value === 'object') {
			const a = value as Record<string, unknown>;
			const type = String(a.type ?? '');
			const typeKey = { Password: 'session.auth_password', Key: 'session.auth_key', Agent: 'session.auth_agent' }[type];
			out.set('auth_method.type', (typeKey && tr(typeKey)) || type);
			for (const [k, v] of Object.entries(a)) if (k !== 'type') flatten(v, `auth_method.${k}`, out, ctx);
			continue;
		}
		if (key === 'route' && Array.isArray(value)) {
			value.forEach((step: Record<string, unknown>, i: number) => {
				const at = `route[${i}]`;
				if (step?.type === 'wireguard') out.set(at, `WireGuard: ${named(String(step.id), names.wireguard)}`);
				else if (step?.type === 'ssh') out.set(at, `SSH: ${named(String(step.session_id), names.session)}`);
				else if (step?.type === 'link') out.set(at, `Reacher Link: ${String(step.name || step.agent)}`);
				else if (step?.type === 'jump') {
					out.set(at, `SSH: ${step.username}@${step.host}:${step.port}`);
					flatten(step.auth_method, `${at}.auth_method`, out, ctx);
				} else if (step?.type === 'proxy') {
					out.set(at, `${String(step.proxy_type ?? 'proxy').toUpperCase()} ${step.host}:${step.port}`);
					for (const k of ['username', 'password', 'password_ref']) flatten(step[k], `${at}.${k}`, out, ctx);
				}
			});
			continue;
		}
		flatten(value, key, out, ctx);
	}
	const kind = s.kind ?? 'ssh';
	out.set('kind', tr(`session.protocol_${kind}`) ?? kind.toUpperCase());
	return out;
}

/** Whether the setting at a path holds a secret. */
export function isSecretPath(path: string, hiddenFields: Set<string>): boolean {
	if (path.startsWith('custom_fields:')) return hiddenFields.has(path);
	const last = path.split('.').pop()!.replace(/\[\d+\]$/, '');
	return SECRET.test(last);
}

/** The rows comparing `sessions`, with settings none of them has left out. */
export function compareSessions(sessions: SessionConfig[], tr: Translate, names: CompareNames = {}): CompareRow[] {
	const all = sessions.map((s) => sessionSettings(s, tr, names));
	const hidden = new Set<string>();
	for (const s of sessions) for (const f of s.custom_fields ?? []) if (f.hidden) hidden.add(`custom_fields:${f.name}`);

	const order: string[] = [];
	const seen = new Set<string>();
	for (const k of FIRST) if (all.some((m) => m.has(k))) { order.push(k); seen.add(k); }
	for (const m of all) for (const k of m.keys()) if (!seen.has(k)) { order.push(k); seen.add(k); }

	return order.map((key) => {
		const cells = all.map((m) => ({ text: m.get(key) ?? null }));
		const first = cells[0]?.text ?? null;
		return {
			key,
			label: key.startsWith('custom_fields:')
				? `${tr('session.custom_fields') ?? 'Custom fields'} › ${key.slice('custom_fields:'.length)}`
				: labelFor(key, tr),
			cells,
			differs: cells.some((c) => c.text !== first),
			secret: isSecretPath(key, hidden)
		};
	});
}
