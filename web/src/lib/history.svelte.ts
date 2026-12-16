// Commands for the command picker (Ctrl+Shift+R), as the app's history
// gives them (src/lib/components/terminal/CommandPicker.svelte):
//
// - the account's synced terminal history (Settings > Sessions > History >
//   sync, on), read from Sync and opened here with the personal vault's key
//   (crates/vault-reader/src/history.rs); kept in this page only, gone at
//   lock;
// - commands typed in this browser's terminals, found the way the app's
//   recorder finds them (crates/web-ssh/src/history.rs), when the app's
//   history records commands; synced only for opted-in SSH shells;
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
let writes = Promise.resolve();
let queued = 0;
let relayAvailable = false;
const active = new Set<AbortController>();

/** Bumped when the lists change, for the picker to read them again. */
export const historyState = $state({ version: 0, loading: false, error: '' });

/** Invalidate captures and outstanding requests before a privacy change. */
export function cancelHistoryRuns(): void {
	for (const controller of active) controller.abort();
	active.clear();
}

/** The unlocked identity and its personal vault, or null at lock (all is forgotten). */
export function setHistorySource(next: Source | null): void {
	cancelHistoryRuns();
	writes = Promise.resolve();
	queued = 0;
	relayAvailable = false;
	key?.free();
	key = null;
	// Each unlock has a distinct generation even if the caller reuses the object.
	source = next && { ...next };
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

// Bound the entire pull (including auth, body reads and pagination) and
// each POST. Race cancellation too: auth may still be waiting for a token
// before it can pass the signal to fetch.
const RELAY_TIMEOUT_MS = 10_000;

async function bounded<T>(parent: AbortSignal, request: (signal: AbortSignal) => Promise<T>): Promise<T> {
	parent.throwIfAborted();
	const controller = new AbortController();
	const abort = () => controller.abort();
	parent.addEventListener('abort', abort, { once: true });
	const timer = setTimeout(abort, RELAY_TIMEOUT_MS);
	const signal = controller.signal;
	try {
		const cancelled = new Promise<never>((_, reject) => {
			signal.addEventListener('abort', () => reject(signal.reason), { once: true });
		});
		return await Promise.race([request(signal), cancelled]);
	} finally {
		clearTimeout(timer);
		parent.removeEventListener('abort', abort);
	}
}

/** Read what is new on Sync (all of it the first time). */
export function refreshSynced(owner?: AbortSignal): Promise<void> {
	if (!source) return Promise.resolve();
	if (loading) return loading;
	const from = source;
	const controller = new AbortController();
	active.add(controller);
	const abort = () => controller.abort();
	owner?.addEventListener('abort', abort, { once: true });
	historyState.loading = true;
	relayAvailable = false;
	loading = bounded(controller.signal, (signal) => pull(from, signal)).catch((e) => {
		if (source === from && !controller.signal.aborted)
			historyState.error = e instanceof Error && e.message.startsWith('web.') ? e.message : 'web.history_unavailable';
	}).finally(() => {
		active.delete(controller);
		owner?.removeEventListener('abort', abort);
		if (from !== source) return;
		loading = null;
		historyState.loading = false;
		historyState.version++;
	});
	return loading;
}

async function pull(from: Source, signal: AbortSignal): Promise<void> {
	if (!key) {
		const response = await fetchBundle(`/api/v1/vaults/${encodeURIComponent(from.vaultId)}/bundle`, { signal });
		signal.throwIfAborted();
		if (!response.ok) throw new Error('web.history_unavailable');
		const bundle = new Uint8Array(await response.arrayBuffer());
		signal.throwIfAborted();
		if (source !== from) return;
		const made = from.identity.historyKey(bundle, from.vaultId);
		if (source !== from) return made.free();
		key = made;
	}
	let reset = false;
	for (let pages = 0; pages < 100_000; pages++) {
		const query = new URLSearchParams({ after: String(cursor.revision), anchor: cursor.anchor });
		const response = await api(`/api/v1/vaults/${encodeURIComponent(from.vaultId)}/terminal-history?${query}`, { signal });
		signal.throwIfAborted();
		if (source !== from) return;
		if (response.status === 409) {
			// The stream started over (another device reset it): read it all again.
			if (reset) throw new Error('web.history_unavailable');
			reset = true;
			cursor = { revision: 0, anchor: '' };
			synced = new Map();
			continue;
		}
		// An older server, or history sync never used: nothing to show.
		if (response.status === 404) {
			historyState.error = '';
			return;
		}
		if (!response.ok) throw new Error('web.history_unavailable');
		const page = await response.json();
		signal.throwIfAborted();
		if (source !== from || !key) return;
		const records = page?.records;
		if (!Array.isArray(records) || !validCursor(page?.cursor) || (page.has_more && !records.length))
			throw new Error('web.history_unavailable');
		for (const change of key.open(records) as Opened[]) apply(change);
		cursor = { revision: page.cursor.revision, anchor: page.cursor.anchor };
		if (page.has_more === false) {
			relayAvailable = true;
			break;
		}
		if (page.has_more !== true) throw new Error('web.history_unavailable');
	}
	trim();
	historyState.error = '';
}

function apply(change: Opened): void {
	if (change.type === 'deleted') {
		if (change.kind === 'run') {
			local = local.filter((c) => c.run !== change.syncId);
			for (const [id, c] of synced) if (c.run === change.syncId) synced.delete(id);
		} else {
			local = local.filter((c) => c.id !== change.syncId);
			synced.delete(change.syncId);
		}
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

function validCursor(value: typeof cursor): boolean {
	return Number.isSafeInteger(value?.revision) && typeof value.anchor === 'string' &&
		(value.revision === 0 ? value.anchor === '' : value.revision > 0 && /^[a-f0-9]{32}$/.test(value.anchor));
}

interface Policy {
	historyMode: string;
	historySync: boolean;
	historyPatterns: string[];
	historyPatternsKnown: boolean;
}

const newId = () => crypto.randomUUID().replaceAll('-', '');

/** Bind one shell (including a broadcast recipient) to its original unlock and policy. */
export function beginHistory(policy: Policy, ssh: boolean, override?: unknown) {
	const recording = () => {
		const mode = override ?? policy.historyMode;
		return mode === 'commands' || mode === 'output';
	};
	const from = source;
	if (!from || !recording()) return null;
	const controller = new AbortController();
	active.add(controller);
	const started = Date.now();
	const run = newId();
	const sync = ssh && policy.historyPatternsKnown && policy.historySync === true;
	const patterns = JSON.stringify(policy.historyPatterns);
	const current = () => !controller.signal.aborted && source === from && recording()
		&& patterns === JSON.stringify(policy.historyPatterns);
	const writable = () => current() && sync && policy.historyPatternsKnown && policy.historySync === true;

	let lastWrite = Promise.resolve();
	let ended = false;
	function close() {
		ended = true;
		controller.abort();
		active.delete(controller);
	}

	return {
		sync,
		signal: controller.signal,
		close,
		// Stop accepting events immediately, but give this run's confirmed
		// writes up to two seconds. Explicit cancellation still wins.
		async eof() {
			if (ended) return;
			ended = true;
			const timer = setTimeout(close, 2000);
			try {
				await Promise.race([
					lastWrite,
					new Promise<void>((done) => controller.signal.addEventListener('abort', () => done(), { once: true }))
				]);
			} finally {
				clearTimeout(timer);
				close();
			}
		},
		exit(code: number) {
			if (!ended && current()) setLocalExit(run, code);
		},
		command(data: Omit<HistoryCommand, 'id' | 'run' | 'exit'> & { redacted: boolean; confirmed: boolean }) {
			if (ended || !current() || !data.text.trim()) return;
			const command = { ...data, id: newId(), run, started, exit: null };
			local.push(command);
			if (local.length > MAX_LOCAL) local = local.slice(-MAX_LOCAL);
			historyState.version++;
			if (data.confirmed !== true || !writable()) return;
			// Bound the backlog if the relay is slow or offline.
			if (queued >= 64) {
				historyState.error = 'web.history_unavailable';
				return;
			}
			queued++;
			// Serialize across tabs. Never use a conflict response as a download cursor.
			lastWrite = writes = writes.then(async () => {
				for (let attempt = 0; attempt < 3 && writable(); attempt++) {
					await refreshSynced(controller.signal);
					if (!writable() || !key || !relayAvailable || historyState.error) return;
					const record = key.sealCommand(command);
					const response = await bounded(controller.signal, (signal) => api(`/api/v1/vaults/${encodeURIComponent(from.vaultId)}/terminal-history`, {
						method: 'POST', signal, headers: { 'Content-Type': 'application/json' },
						body: JSON.stringify({ cursor, records: [record] })
					}));
					if (!writable()) return;
					if (response.status === 409) continue;
					if (!response.ok) break;
					// Leave the read cursor alone. The picker will authenticate the
					// returned record on its next pull and deduplicate by sync id.
					return;
				}
				if (writable()) historyState.error = 'web.history_unavailable';
			}).finally(() => {
				if (from === source) queued--;
			}).catch(() => {
				if (writable()) historyState.error = 'web.history_unavailable';
			});
		}
	};
}

/** The exit code of the last command of a run, from shell integration. */
function setLocalExit(run: string, code: number): void {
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
	const all = [...local.filter((c) => !synced.has(c.id)), ...synced.values()]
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
