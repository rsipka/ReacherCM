/**
 * Ansible inventories as the files on disk say them, INI or YAML.
 *
 * One model for both formats: hosts with their own variables, and groups
 * with member hosts, child groups and variables. `all` and `ungrouped` are
 * implicit, as in Ansible: a host in no group is ungrouped, and variables
 * for every host sit on the group `all`.
 *
 * Variable values are kept as the text a person would write after `=`:
 * `22`, `true`, `-o ProxyJump=admin@bastion`. The writers quote what needs
 * quoting; the YAML writer reads each value as YAML, so `22` stays a number
 * and `"22"` a string.
 */
import { parse as parseYaml, stringify as stringifyYaml, isMap, isScalar, parseDocument, visit } from 'yaml';

// Ansible reads YAML as PyYAML does, YAML 1.1: `yes` and `on` are booleans there.
const YAML_OPTS = { version: '1.1' as const };

export type InventoryFormat = 'ini' | 'yaml';

export interface InvHost {
	name: string;
	vars: Record<string, string>;
}

export interface InvGroup {
	name: string;
	hosts: string[];
	children: string[];
	vars: Record<string, string>;
}

export interface Inventory {
	hosts: InvHost[];
	groups: InvGroup[];
}

export function emptyInventory(): Inventory {
	return { hosts: [], groups: [] };
}

/** By file name: YAML for .yml/.yaml, INI for everything else (hosts, .ini). */
export function formatOf(path: string): InventoryFormat {
	return /\.ya?ml$/i.test(path) ? 'yaml' : 'ini';
}

// ---- Model helpers ----------------------------------------------------------

export function findGroup(inv: Inventory, name: string): InvGroup | undefined {
	return inv.groups.find((g) => g.name === name);
}

function ensureGroup(inv: Inventory, name: string): InvGroup {
	let g = findGroup(inv, name);
	if (!g) {
		g = { name, hosts: [], children: [], vars: {} };
		// `all` first, as the writers put it.
		if (name === 'all') inv.groups.unshift(g);
		else inv.groups.push(g);
	}
	return g;
}

function ensureHost(inv: Inventory, name: string): InvHost {
	let h = inv.hosts.find((x) => x.name === name);
	if (!h) {
		h = { name, vars: {} };
		inv.hosts.push(h);
	}
	return h;
}

/** The groups a host is listed in, by name. */
export function groupsOfHost(inv: Inventory, host: string): string[] {
	return inv.groups.filter((g) => g.hosts.includes(host)).map((g) => g.name);
}

/** Put a host in exactly these groups (created when missing). */
export function setHostGroups(inv: Inventory, host: string, groups: string[]): void {
	const want = new Set(groups.filter((g) => g && g !== 'all' && g !== 'ungrouped'));
	for (const g of inv.groups) {
		const has = g.hosts.includes(host);
		if (has && !want.has(g.name)) g.hosts = g.hosts.filter((h) => h !== host);
		if (!has && want.has(g.name)) g.hosts = [...g.hosts, host];
	}
	for (const name of want) {
		if (!findGroup(inv, name)) inv.groups.push({ name, hosts: [host], children: [], vars: {} });
	}
}

/** Rename a host everywhere it is listed. */
export function renameHost(inv: Inventory, from: string, to: string): void {
	for (const h of inv.hosts) if (h.name === from) h.name = to;
	for (const g of inv.groups) g.hosts = g.hosts.map((h) => (h === from ? to : h));
}

/** Rename a group everywhere it is named, as a group or a child. */
export function renameGroup(inv: Inventory, from: string, to: string): void {
	for (const g of inv.groups) {
		if (g.name === from) g.name = to;
		g.children = g.children.map((c) => (c === from ? to : c));
	}
}

export function removeHost(inv: Inventory, name: string): void {
	inv.hosts = inv.hosts.filter((h) => h.name !== name);
	for (const g of inv.groups) g.hosts = g.hosts.filter((h) => h !== name);
}

export function removeGroup(inv: Inventory, name: string): void {
	inv.groups = inv.groups.filter((g) => g.name !== name);
	for (const g of inv.groups) g.children = g.children.filter((c) => c !== name);
}

/** Valid as an Ansible group name: letters, digits, underscores, not leading digit. */
export function isValidGroupName(name: string): boolean {
	return /^[A-Za-z_][A-Za-z0-9_]*$/.test(name);
}

/** A host name or pattern as INI can carry it: no spaces, no brackets that are not a range. */
export function isValidHostName(name: string): boolean {
	return name.length > 0 && !/[\s#;=]/.test(name);
}

export interface InventoryProblem {
	kind: 'host_empty' | 'host_dup' | 'host_bad' | 'group_empty' | 'group_dup' | 'group_bad' | 'child_missing' | 'child_cycle' | 'var_bad';
	name: string;
}

/** What would make Ansible refuse the file or read it differently from what is shown. */
export function validate(inv: Inventory): InventoryProblem[] {
	const out: InventoryProblem[] = [];
	const seenH = new Set<string>();
	for (const h of inv.hosts) {
		if (!h.name.trim()) out.push({ kind: 'host_empty', name: '' });
		else if (seenH.has(h.name)) out.push({ kind: 'host_dup', name: h.name });
		else if (!isValidHostName(h.name)) out.push({ kind: 'host_bad', name: h.name });
		seenH.add(h.name);
		for (const k of Object.keys(h.vars)) if (!isValidVarName(k)) out.push({ kind: 'var_bad', name: `${h.name}: ${k}` });
	}
	const seenG = new Set<string>();
	for (const g of inv.groups) {
		if (!g.name.trim()) out.push({ kind: 'group_empty', name: '' });
		else if (seenG.has(g.name)) out.push({ kind: 'group_dup', name: g.name });
		else if (!isValidGroupName(g.name)) out.push({ kind: 'group_bad', name: g.name });
		seenG.add(g.name);
		for (const c of g.children) if (!findGroup(inv, c)) out.push({ kind: 'child_missing', name: `${g.name} → ${c}` });
		for (const k of Object.keys(g.vars)) if (!isValidVarName(k)) out.push({ kind: 'var_bad', name: `${g.name}: ${k}` });
	}
	for (const g of inv.groups) if (reaches(inv, g.name, g.name, new Set())) out.push({ kind: 'child_cycle', name: g.name });
	return out;
}

function reaches(inv: Inventory, from: string, target: string, seen: Set<string>): boolean {
	const g = findGroup(inv, from);
	if (!g) return false;
	for (const c of g.children) {
		if (c === target) return true;
		if (seen.has(c)) continue;
		seen.add(c);
		if (reaches(inv, c, target, seen)) return true;
	}
	return false;
}

export function isValidVarName(name: string): boolean {
	return /^[A-Za-z_][A-Za-z0-9_]*$/.test(name);
}

// ---- INI ----------------------------------------------------------------------

/** Split a line as Python's shlex does for Ansible's INI host lines. */
export function shlexSplit(line: string): string[] {
	const out: string[] = [];
	let cur = '';
	let has = false;
	let quote: '"' | "'" | null = null;
	for (let i = 0; i < line.length; i++) {
		const c = line[i];
		if (quote) {
			if (c === quote) quote = null;
			else if (c === '\\' && quote === '"' && (line[i + 1] === '"' || line[i + 1] === '\\')) cur += line[++i];
			else cur += c;
		} else if (c === '"' || c === "'") {
			quote = c;
			has = true;
		} else if (c === '\\' && i + 1 < line.length) {
			cur += line[++i];
			has = true;
		} else if (/\s/.test(c)) {
			if (has || cur) out.push(cur);
			cur = '';
			has = false;
		} else if (c === '#' && !cur && !has) {
			break;
		} else {
			cur += c;
			has = true;
		}
	}
	if (has || cur) out.push(cur);
	return out;
}

/** Quote a value for an INI line only when it needs it. */
export function iniQuote(value: string): string {
	if (value !== '' && /^[^\s"'#;\\]+$/.test(value)) return value;
	return '"' + value.replace(/\\/g, '\\\\').replace(/"/g, '\\"') + '"';
}

function splitKv(token: string): [string, string] | null {
	const i = token.indexOf('=');
	if (i <= 0) return null;
	return [token.slice(0, i), token.slice(i + 1)];
}

export function parseIni(text: string): Inventory {
	const inv = emptyInventory();
	let section: { group: string; kind: 'hosts' | 'vars' | 'children' } = { group: 'ungrouped', kind: 'hosts' };
	for (const raw of text.split(/\r?\n/)) {
		const line = raw.trim();
		if (!line || line.startsWith('#') || line.startsWith(';')) continue;
		const sec = /^\[([^\]]+)\]\s*(?:[#;].*)?$/.exec(line);
		if (sec) {
			const [name, kind] = sec[1].trim().split(':');
			const k = kind === 'vars' ? 'vars' : kind === 'children' ? 'children' : 'hosts';
			section = { group: name, kind: k };
			if (name !== 'all' && name !== 'ungrouped') ensureGroup(inv, name);
			continue;
		}
		if (section.kind === 'vars') {
			// `key=value`, the rest of the line is the value.
			const i = line.indexOf('=');
			if (i <= 0) continue;
			const key = line.slice(0, i).trim();
			let value = line.slice(i + 1).trim();
			const t = shlexSplit(value);
			if (t.length === 1 && /^["']/.test(value)) value = t[0];
			setGroupVar(inv, section.group, key, value);
			continue;
		}
		if (section.kind === 'children') {
			const child = shlexSplit(line)[0];
			if (!child || section.group === 'all') {
				if (child) ensureGroup(inv, child);
				continue;
			}
			ensureGroup(inv, child);
			const g = ensureGroup(inv, section.group);
			if (!g.children.includes(child)) g.children.push(child);
			continue;
		}
		const tokens = shlexSplit(line);
		if (tokens.length === 0) continue;
		const host = ensureHost(inv, tokens[0]);
		for (const tok of tokens.slice(1)) {
			const kv = splitKv(tok);
			if (kv) host.vars[kv[0]] = kv[1];
		}
		if (section.group !== 'all' && section.group !== 'ungrouped') {
			const g = ensureGroup(inv, section.group);
			if (!g.hosts.includes(host.name)) g.hosts.push(host.name);
		}
	}
	return inv;
}

function setGroupVar(inv: Inventory, group: string, key: string, value: string): void {
	if (group === 'ungrouped') return;
	const g = ensureGroup(inv, group);
	g.vars[key] = value;
}

function hostLine(h: InvHost): string {
	const parts = [h.name];
	for (const [k, v] of Object.entries(h.vars)) parts.push(`${k}=${iniQuote(v)}`);
	return parts.join(' ');
}

export function writeIni(inv: Inventory): string {
	const out: string[] = [];
	const written = new Set<string>();
	const lineFor = (name: string): string => {
		const h = inv.hosts.find((x) => x.name === name) ?? { name, vars: {} };
		// Host variables go on the host's first line only; Ansible merges them.
		if (written.has(name)) return name;
		written.add(name);
		return hostLine(h);
	};
	const grouped = new Set(inv.groups.flatMap((g) => g.hosts));
	const ungrouped = inv.hosts.filter((h) => !grouped.has(h.name));
	if (ungrouped.length > 0) {
		for (const h of ungrouped) out.push(lineFor(h.name));
		out.push('');
	}
	const all = findGroup(inv, 'all');
	if (all && Object.keys(all.vars).length > 0) {
		out.push('[all:vars]');
		for (const [k, v] of Object.entries(all.vars)) out.push(`${k}=${iniQuote(v)}`);
		out.push('');
	}
	for (const g of inv.groups) {
		if (g.name === 'all' || g.name === 'ungrouped') continue;
		// A group with only children or variables is declared by those sections.
		if (g.hosts.length > 0 || (g.children.length === 0 && Object.keys(g.vars).length === 0)) {
			out.push(`[${g.name}]`);
			for (const h of g.hosts) out.push(lineFor(h));
			out.push('');
		}
		if (g.children.length > 0) {
			out.push(`[${g.name}:children]`);
			for (const c of g.children) out.push(c);
			out.push('');
		}
		if (Object.keys(g.vars).length > 0) {
			out.push(`[${g.name}:vars]`);
			for (const [k, v] of Object.entries(g.vars)) out.push(`${k}=${iniQuote(v)}`);
			out.push('');
		}
	}
	return out.join('\n').replace(/\n+$/, '') + '\n';
}

// ---- YAML ---------------------------------------------------------------------

function scalarText(v: unknown): string {
	if (v === null || v === undefined) return '';
	if (typeof v === 'string') return v;
	if (typeof v === 'number' || typeof v === 'boolean') return String(v);
	// Lists and maps as one-line YAML (flow style), which reads back the same.
	return stringifyYaml(v, { ...YAML_OPTS, collectionStyle: 'flow', lineWidth: 0 }).trim();
}

/** A string that YAML would read as something else gets quoted in the text form. */
function stringText(v: unknown): string {
	if (typeof v !== 'string') return scalarText(v);
	const back = safeYaml(v);
	return typeof back === 'string' && back === v ? v : JSON.stringify(v);
}

function safeYaml(text: string): unknown {
	try {
		return parseYaml(text, YAML_OPTS);
	} catch {
		return text;
	}
}

function varsFrom(node: unknown): Record<string, string> {
	const out: Record<string, string> = {};
	if (node && typeof node === 'object' && !Array.isArray(node)) {
		for (const [k, v] of Object.entries(node as Record<string, unknown>)) out[k] = stringText(v);
	}
	return out;
}

export function parseYamlInventory(text: string): Inventory {
	const inv = emptyInventory();
	// Keys are names: `e1` or `0x10` is a host name, never a number.
	const parsed = parseDocument(text, YAML_OPTS);
	if (parsed.errors.length > 0) throw parsed.errors[0];
	visit(parsed, {
		Pair(_, pair) {
			if (isScalar(pair.key) && typeof pair.key.source === 'string') pair.key.value = pair.key.source;
		}
	});
	const doc = parsed.toJS() as unknown;
	if (!doc || typeof doc !== 'object') return inv;
	const walk = (name: string, node: unknown, parent: string | null) => {
		const isTop = name === 'all' || name === 'ungrouped';
		if (!isTop) {
			ensureGroup(inv, name);
			if (parent && parent !== 'all') {
				const p = ensureGroup(inv, parent);
				if (!p.children.includes(name)) p.children.push(name);
			}
		}
		if (!node || typeof node !== 'object') return;
		const n = node as Record<string, unknown>;
		if (n.hosts && typeof n.hosts === 'object') {
			for (const [hn, hv] of Object.entries(n.hosts as Record<string, unknown>)) {
				const h = ensureHost(inv, hn);
				Object.assign(h.vars, varsFrom(hv));
				if (!isTop) {
					const g = ensureGroup(inv, name);
					if (!g.hosts.includes(hn)) g.hosts.push(hn);
				}
			}
		}
		if (n.vars && typeof n.vars === 'object' && name !== 'ungrouped') {
			const g = ensureGroup(inv, name);
			Object.assign(g.vars, varsFrom(n.vars));
		}
		if (n.children && typeof n.children === 'object') {
			for (const [cn, cv] of Object.entries(n.children as Record<string, unknown>)) walk(cn, cv, name);
		}
	};
	for (const [name, node] of Object.entries(doc as Record<string, unknown>)) walk(name, node, null);
	// `all` only carries variables; it is never listed as a group of its own.
	const all = findGroup(inv, 'all');
	if (all && Object.keys(all.vars).length === 0) inv.groups = inv.groups.filter((g) => g !== all);
	return inv;
}

function yamlVars(vars: Record<string, string>): Record<string, unknown> {
	const out: Record<string, unknown> = {};
	for (const [k, v] of Object.entries(vars)) out[k] = v === '' ? '' : safeYaml(v);
	return out;
}

export function writeYamlInventory(inv: Inventory): string {
	const grouped = new Set(inv.groups.flatMap((g) => g.hosts));
	const hostVars = (name: string, first: Set<string>) => {
		const h = inv.hosts.find((x) => x.name === name);
		if (!h || first.has(name) || Object.keys(h.vars).length === 0) return null;
		first.add(name);
		return yamlVars(h.vars);
	};
	const first = new Set<string>();
	const all: Record<string, unknown> = {};
	const ungrouped = inv.hosts.filter((h) => !grouped.has(h.name));
	if (ungrouped.length > 0) {
		const hosts: Record<string, unknown> = {};
		for (const h of ungrouped) hosts[h.name] = hostVars(h.name, first);
		all.hosts = hosts;
	}
	const allGroup = findGroup(inv, 'all');
	if (allGroup && Object.keys(allGroup.vars).length > 0) all.vars = yamlVars(allGroup.vars);
	const children: Record<string, unknown> = {};
	for (const g of inv.groups) {
		if (g.name === 'all' || g.name === 'ungrouped') continue;
		const node: Record<string, unknown> = {};
		if (g.hosts.length > 0) {
			const hosts: Record<string, unknown> = {};
			for (const h of g.hosts) hosts[h] = hostVars(h, first);
			node.hosts = hosts;
		}
		if (g.children.length > 0) {
			const ch: Record<string, unknown> = {};
			for (const c of g.children) ch[c] = null;
			node.children = ch;
		}
		if (Object.keys(g.vars).length > 0) node.vars = yamlVars(g.vars);
		children[g.name] = Object.keys(node).length > 0 ? node : null;
	}
	if (Object.keys(children).length > 0) all.children = children;
	const doc = parseDocument('{}', YAML_OPTS);
	doc.contents = doc.createNode({ all }) as typeof doc.contents;
	if (isMap(doc.contents)) doc.contents.flow = false;
	const body = doc.toString({ lineWidth: 0, nullStr: '' });
	return '---\n' + body;
}

// ---- Both -----------------------------------------------------------------------

export function parseInventory(text: string, format: InventoryFormat): Inventory {
	return format === 'yaml' ? parseYamlInventory(text) : parseIni(text);
}

export function writeInventory(inv: Inventory, format: InventoryFormat): string {
	return format === 'yaml' ? writeYamlInventory(inv) : writeIni(inv);
}

/** True when the file has comments that a rewrite from the editor would drop. */
export function hasComments(text: string): boolean {
	return text.split(/\r?\n/).some((l) => /^\s*[#;]/.test(l) && !/^\s*---\s*$/.test(l));
}

// ---- Well-known host variables, shown as their own fields ------------------------

export const HOST_FIELDS = ['ansible_host', 'ansible_port', 'ansible_user'] as const;

// ---- Inventory written by earlier versions (kept in the project record) -------

export interface LegacyHost {
	name: string;
	ansibleHost: string | null;
	ansiblePort: number | null;
	ansibleUser: string | null;
	groups: string[];
	variables: Record<string, string>;
}

export interface LegacyGroup {
	name: string;
	variables: Record<string, string>;
	children: string[];
}

/** Merge the host list earlier versions kept in the app into an inventory. */
export function mergeLegacy(inv: Inventory, hosts: LegacyHost[], groups: LegacyGroup[]): Inventory {
	const next: Inventory = structuredClone(inv);
	for (const lg of groups) {
		if (!lg.name.trim()) continue;
		const g = ensureGroup(next, lg.name.trim());
		Object.assign(g.vars, lg.variables);
		for (const c of lg.children) if (!g.children.includes(c)) g.children.push(c);
	}
	for (const lh of hosts) {
		if (!lh.name.trim()) continue;
		const h = ensureHost(next, lh.name.trim());
		if (lh.ansibleHost) h.vars.ansible_host = lh.ansibleHost;
		if (lh.ansiblePort) h.vars.ansible_port = String(lh.ansiblePort);
		if (lh.ansibleUser) h.vars.ansible_user = lh.ansibleUser;
		Object.assign(h.vars, lh.variables);
		for (const gname of lh.groups) {
			const g = ensureGroup(next, gname);
			if (!g.hosts.includes(h.name)) g.hosts.push(h.name);
		}
	}
	return next;
}
