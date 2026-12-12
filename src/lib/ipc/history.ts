import { invoke } from '@tauri-apps/api/core';
import type { SessionLogConfig } from './ssh.js';

/** What a tab records: commands only, or commands and output. */
export type HistoryLevel = 'commands' | 'output';
/** A session's choice; null or unset: the default from Settings. */
export type HistoryMode = 'off' | HistoryLevel;

export interface RunMeta {
	sessionId?: string | null;
	name: string;
	/** ssh, telnet, serial, local, wsl. */
	protocol: string;
	host: string;
	user: string;
}

export interface TapConfig {
	meta: RunMeta;
	level: HistoryLevel | null;
	/** Passwords this session uses, masked wherever they show up. */
	secrets: string[];
	/** The user's own patterns to mask, one regex each. */
	patterns: string[];
	/** The file log, for terminals that do not log on their own (all but SSH). */
	log: SessionLogConfig | null;
}

export interface TapStatus {
	recording: HistoryLevel | null;
	paused: boolean;
	logFile: string | null;
}

export interface HistoryQuery {
	text: string;
	sessionId?: string | null;
	host?: string | null;
	kind?: 'all' | 'commands' | 'output';
	from?: number | null;
	to?: number | null;
	limit?: number;
}

export interface HistoryHit {
	kind: 'command' | 'output';
	id: string;
	run: string;
	/** Milliseconds since 1970. */
	at: number;
	text: string;
	cwd: string | null;
	exit: number | null;
	redacted: boolean;
	sessionId: string | null;
	name: string;
	host: string;
	protocol: string;
	/** The computer it was recorded on. */
	device: string;
}

export type HistoryForget =
	| { what: 'command'; id: string }
	| { what: 'output'; id: string }
	| { what: 'run'; id: string }
	| { what: 'host'; host: string }
	| { what: 'session'; sessionId: string }
	| { what: 'all' };

export interface HistoryRetention {
	outputDays: number;
	commandDays: number;
	maxMb: number;
}

export interface HistoryStats {
	runs: number;
	commands: number;
	outputs: number;
	bytes: number;
}

export function historyStart(stream: string, config: TapConfig): Promise<TapStatus> {
	return invoke<TapStatus>('history_start', { stream, config });
}

export function historyCheckMaskPattern(
	pattern: string, before: string, selection: string, after: string
): Promise<boolean> {
	return invoke<boolean>('history_check_mask_pattern', { pattern, before, selection, after });
}

export function historyStop(stream: string): Promise<void> {
	return invoke('history_stop', { stream });
}

export function historyPause(stream: string, paused: boolean): Promise<TapStatus | null> {
	return invoke<TapStatus | null>('history_pause', { stream, paused });
}

export function historySearch(query: HistoryQuery): Promise<HistoryHit[]> {
	return invoke<HistoryHit[]>('history_search', { query });
}

/** A command from the server's own shell history (Atuin, fish, zsh, bash). */
export interface ServerCommand {
	text: string;
	source: 'atuin' | 'fish' | 'zsh' | 'bash';
}

/** The server's shell history over an open SSH connection, newest first,
 *  secrets left out; read fresh, never stored. */
export function historyServerCommands(connectionId: string, patterns: string[]): Promise<ServerCommand[]> {
	return invoke<ServerCommand[]>('history_server_commands', { connectionId, patterns });
}

/** Where this computer's Atuin history is (none when Atuin is not set up). */
export interface AtuinStatus {
	path: string | null;
	commands: number | null;
	error: string | null;
}

export interface AtuinQuery {
	/** Words that must all be in the command. */
	text?: string;
	/** One Atuin session (a shell), oldest first. */
	session?: string | null;
	/** Each command once, at its newest use; secrets left out. */
	unique?: boolean;
	limit?: number;
}

/** A command from this computer's Atuin history. */
export interface AtuinHit {
	id: string;
	/** Milliseconds since 1970. */
	at: number;
	durationMs: number | null;
	text: string;
	cwd: string | null;
	exit: number | null;
	session: string;
	host: string;
	user: string;
	redacted: boolean;
}

export function historyAtuinStatus(): Promise<AtuinStatus> {
	return invoke<AtuinStatus>('history_atuin_status');
}

/** This computer's Atuin history, read-only and never stored. */
export function historyAtuinSearch(query: AtuinQuery, patterns: string[]): Promise<AtuinHit[]> {
	return invoke<AtuinHit[]>('history_atuin_search', { query, patterns });
}

export function historyTranscript(run: string): Promise<HistoryHit[]> {
	return invoke<HistoryHit[]>('history_transcript', { run });
}

export function historyForget(what: HistoryForget): Promise<void> {
	return invoke('history_forget', { what });
}

export function historyConfigure(retention: HistoryRetention): Promise<void> {
	return invoke('history_configure', { retention });
}

export interface HistorySyncStatus {
	/** When the last sync finished, in ms. */
	lastSync: number | null;
	/** 'needs_account' when the personal vault is not on a Reacher CM account. */
	error: string | null;
}

/** Desktop only: this device's opt-in to history sync through the account. */
export function historySyncConfigure(enabled: boolean): Promise<void> {
	return invoke('history_sync_configure', { enabled });
}

export function historySyncStatus(): Promise<HistorySyncStatus> {
	return invoke<HistorySyncStatus>('history_sync_status');
}

export function historyStats(): Promise<HistoryStats> {
	return invoke<HistoryStats>('history_stats');
}
