// Commands for the command picker (Ctrl+Shift+R), as the app's history
// gives them (src/lib/components/terminal/CommandPicker.svelte):
//
// - the account's synced terminal history (Settings > Sessions > History >
//   sync, on), read from Sync and opened here with the personal vault's key
//   (crates/vault-reader/src/history.rs); kept in this page only, gone at
//   lock;
// - commands typed in this browser's terminals, found the way the app's
//   recorder finds them (crates/web-ssh/src/history.rs), when the app's
//   history records commands; also kept in this page only, not uploaded;
// - a server's own shell history, read over SSH when the picker opens.

import { api } from './auth';
import { fetchBundle } from './vault';
import type { WebHistoryKey, WebIdentity } from './wasm';

/** One command, newest use wins. */
export interface HistoryCommand {
	/** Unique in the list (a synced record's id, or one made here). */
	id: string;
	text: string;
	/** Milliseconds. */
	at: number;
	exit: number | null;
	sessionId: string | null;
	/** The tab's name and host, to say where it ran. */
	name: string;
	host: string;
	/** The run (one terminal) it belongs to, for deletions of whole runs. */
	run: string;
}

/** A command from a server's own shell history. */
export interface ServerCommand {
	text: string;
	/** atuin, fish, zsh or bash. */
	source: string;
}

/** Synced records beyond this many: the oldest are let go. */
const MAX_SYNCED = 50_000;
/** Commands typed here, the same. */
const MAX_LOCAL = 5_000;

interface Source {
	identity: WebIdentity;
	vaultId: string;
}

let source: Source | null = null;
let key: WebHistoryKey | null = null;
let cursor = { revision: 0, anchor: '' };
let synced = new Map<string, HistoryCommand>();
let loading: Promise<void> | null = null;
let local: HistoryCommand[] = [];
let localSeq = 0;

/** Bumped when the lists change, for the picker to read them again. */
export const historyState = $state({ version: 0, loading: false, error: '' });

/** The unlocked identity and its personal vault, or null at lock (all is forgotten). */
export function setHistorySource(next: Source | null): void {
	key?.free();
	key = null;
	source = next;
	cursor = { revision: 0, anchor: '' };
	synced = new Map();
	local = [];
	loading = null;
	historyState.loading = false;
	historyState.error = '';
	historyState.version++;
}

interface Opened {
	type: 'command' | 'deleted';
	syncId: string;
	run?: string;
	at?: number;
	text?: string;
	exit?: number | null;
	sessionId?: string | null;
	name?: string;
	host?: string;
	kind?: string;
}

/** Read what is new on Sync (all of it the first time). */
export function refreshSynced(): Promise<void> {
	if (!source) return Promise.resolve();
	loading ??= pull(source).finally(() => {
		loading = null;
		historyState.loading = false;
	});
	return loading;
}

async function pull(from: Source): Promise<void> {
	historyState.loading = true;
	try {
		if (!key) {
			const response = await fetchBundle(`/api/v1/vaults/${encodeURIComponent(from.vaultId)}/bundle`);
			if (!response.ok) throw new Error('web.history_unavailable');
			const made = from.identity.historyKey(new Uint8Array(await response.arrayBuffer()));
			if (source !== from) return made.free();
			key = made;
		}
		for (let pages = 0; pages < 100_000; pages++) {
			const query = new URLSearchParams({ after: String(cursor.revision), anchor: cursor.anchor });
			const response = await api(`/api/v1/vaults/${encodeURIComponent(from.vaultId)}/terminal-history?${query}`);
			if (source !== from) return;
			if (response.status === 409) {
				// The stream started over (another device reset it): read it all again.
				cursor = { revision: 0, anchor: '' };
				synced = new Map();
				continue;
			}
			// An older server, or history sync never used: nothing to show.
			if (response.status === 404) break;
			if (!response.ok) throw new Error('web.history_unavailable');
			const page = await response.json();
			if (source !== from || !key) return;
			const records = Array.isArray(page?.records) ? page.records : [];
			for (const change of key.open(records) as Opened[]) apply(change);
			if (typeof page?.cursor?.revision === 'number') cursor = { revision: page.cursor.revision, anchor: String(page.cursor.anchor ?? '') };
			if (!page?.has_more || !records.length) break;
		}
		trim();
		historyState.error = '';
	} catch (e) {
		if (source === from) historyState.error = e instanceof Error && e.message.startsWith('web.') ? e.message : 'web.history_unavailable';
	} finally {
		if (source === from) historyState.version++;
	}
}

function apply(change: Opened): void {
	if (change.type === 'deleted') {
		if (change.kind === 'run') {
			for (const [id, c] of synced) if (c.run === change.syncId) synced.delete(id);
		} else synced.delete(change.syncId);
		return;
	}
	synced.set(change.syncId, {
		id: change.syncId,
		text: change.text ?? '',
		at: change.at ?? 0,
		exit: change.exit ?? null,
		sessionId: change.sessionId ?? null,
		name: change.name ?? '',
		host: change.host ?? '',
		run: change.run ?? ''
	});
}

function trim(): void {
	if (synced.size <= MAX_SYNCED) return;
	const keep = [...synced.values()].sort((a, b) => b.at - a.at).slice(0, MAX_SYNCED);
	synced = new Map(keep.map((c) => [c.id, c]));
}

/** A command typed in one of this page's terminals. */
export function addLocalCommand(command: Omit<HistoryCommand, 'id'>): void {
	if (!source || !command.text.trim()) return;
	local.push({ ...command, id: `local-${++localSeq}` });
	if (local.length > MAX_LOCAL) local = local.slice(-MAX_LOCAL);
	historyState.version++;
}

/** The exit code of the last command of a run, from shell integration. */
export function setLocalExit(run: string, code: number): void {
	for (let i = local.length - 1; i >= 0; i--) {
		if (local[i].run !== run) continue;
		if (local[i].exit === null) {
			local[i].exit = code;
			historyState.version++;
		}
		return;
	}
}

/**
 * Commands newest first, each once (where it last ran, with how many times
 * it was run), matching `text` anywhere, of one session or all.
 */
export function searchCommands(text: string, sessionId: string | null, limit = 500): { command: HistoryCommand; count: number }[] {
	const q = text.trim().toLowerCase();
	const all = [...local, ...synced.values()]
		.filter((c) => (!sessionId || c.sessionId === sessionId) && (!q || c.text.toLowerCase().includes(q)))
		.sort((a, b) => b.at - a.at);
	const seen = new Map<string, { command: HistoryCommand; count: number }>();
	const out: { command: HistoryCommand; count: number }[] = [];
	for (const command of all) {
		const k = command.text.trim();
		if (!k) continue;
		const row = seen.get(k);
		if (row) row.count++;
		else if (out.length < limit) {
			const fresh = { command, count: 1 };
			seen.set(k, fresh);
			out.push(fresh);
		}
	}
	return out;
}
