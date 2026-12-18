import { ensureSessionWireguard, ensureWireguard } from '#lib/state/wireguard.svelte.js';
import { invoke } from '@tauri-apps/api/core';
import type { SshOptions, TerminalOptions, X11Desktop } from './sessions';
import type { SecretRef } from './pwmanager';

/** The multiplexer on the server: tmux, Byobu (tmux with its own config)
 *  or Zellij (attach only: no views, windows or status option). */
export type TmuxTool = 'tmux' | 'byobu' | 'zellij';

/** What a connect asks of tmux on the server (see #lib/terminal/tmux). */
export interface TmuxStart {
  /** The tmux session to attach to, or create (a new one, when asking). */
  name: string;
  /** Ask first, from the server's tmux sessions (see sshTmuxChosen). */
  ask?: boolean;
  /** tmux's mouse mode on for this session. */
  mouse?: boolean;
  /** The tab's own view of the session, `{name}-{view}`: a session grouped
   *  with it, so the tab shows a window of its own. */
  view?: string;
  /** The window the view opens on: 'new', or a window id ('@3'); unset:
   *  the one with the latest activity. */
  window?: string;
  /** tmux's status line off in the view. */
  hideStatus?: boolean;
  /** The name earlier versions gave the same session: attached to instead
   *  while only it is on the server (see sshTmuxChosen). */
  legacy?: string;
  /** Unset: tmux. */
  tool?: TmuxTool;
}

/** One window of a tab's tmux session. */
export interface TmuxWindow {
  /** tmux's id for it ('@3'). */
  id: string;
  index: number;
  name: string;
  /** The program in its active pane. */
  command: string;
  panes: number;
  /** The one the tab shows. */
  active: boolean;
}

/** What a tab's tmux windows dialog does to its view. */
export type TmuxWindowOp =
  | { kind: 'select'; window: string }
  | { kind: 'rename'; window: string; name: string }
  | { kind: 'close'; window: string }
  | { kind: 'new' };

/** One of the server's tmux sessions. */
export interface TmuxListed {
  name: string;
  windows: number;
  attached: number;
  /** Last activity, Unix seconds; 0: not known (Zellij). */
  activity: number;
  /** A Zellij session that ended; attaching restores it. */
  exited?: boolean;
}

export interface JumpHostConnectParams {
  host: string;
  port: number;
  username: string;
  authMethod: string;
  agentKey?: SshOptions['agent_key'];
  password?: string;
  keyPath?: string;
  keyPassphrase?: string;
  /** An imported key, used instead of keyPath. See ipc/sshkeys. */
  keyId?: string;
  /** Password-manager entries, resolved by the backend at connect; they win over the plaintext. */
  passwordRef?: SecretRef;
  keyPassphraseRef?: SecretRef;
}

export interface ProxyConfig {
  proxy_type: string;
  host: string;
  port: number;
  username?: string;
  password?: string;
  /** A password-manager entry for the proxy password. */
  password_ref?: SecretRef;
}

export interface SshConnectParams {
  /** The saved login selected with Connect with, including on reconnect. */
  oneOffCredentialId?: string;
  /** Only the verification login for a newly deployed vault key. */
  deploymentKeyTest?: boolean;
  /** Exact public line installed by the Immurok deployment operation. */
  deploymentImmurokKey?: string;
  id: string;
  host: string;
  port: number;
  username: string;
  authMethod: string;
  agentKey?: SshOptions['agent_key'];
  password?: string;
  keyPath?: string;
  keyPassphrase?: string;
  /** An imported key, used instead of keyPath. See ipc/sshkeys. */
  keyId?: string;
  /** Password-manager entries, resolved by the backend at connect; they win over the plaintext. */
  passwordRef?: SecretRef;
  keyPassphraseRef?: SecretRef;
  cols: number;
  rows: number;
  jumpChain?: JumpHostConnectParams[];
  proxy?: ProxyConfig;
  /** Optional per-session login shell (e.g. "fish" or "fish -l"). Empty = remote default. */
  shell?: string;
  /** Type the shell colour/prompt setup after login (off unless asked for). */
  injectColors?: boolean;
  /** Write the session to a text file; null or absent logs nothing. */
  sessionLog?: SessionLogConfig | null;
  /** Keep the server's login message (MOTD) on screen (default true). */
  showLoginMessage?: boolean;
  /** Key sessions: also offer the SSH agent's keys if the session's key is refused. Off unless the session says so. */
  tryAgentKeys?: boolean;
  /** The session's ssh_config settings, applied by the backend at connect. */
  sshOptions?: SshOptions | null;
  /**
   * The saved session this connect is for. Required with any password-manager
   * entry: the backend takes the entries from the stored session, and only
   * those the user approved for it.
   */
  sessionId?: string | null;
  /** Start inside this tmux session on the server (attach or create);
   *  absent: no tmux. See #lib/terminal/tmux. */
  tmux?: TmuxStart | null;
  /** Start this desktop over X11 forwarding, in a window of its own,
   *  instead of a shell (desktop apps only). */
  x11Desktop?: X11Desktop | null;
  /** Terminal type, Backspace and encoding; absent: the defaults. */
  terminal?: TerminalOptions | null;
  /** A line typed once the server has gone quiet after login (a server
   *  management controller's serial console command). Kept on the tab
   *  only; not sent to the backend. */
  afterLogin?: string;
  /** A WireGuard profile whose tunnel carries the connection; brought up
   *  first (asking the person) when it is off. */
  wireguard?: string | null;
  /** The session's other addresses, for a reconnect to fall back on when
   *  the one it used no longer answers (a laptop that left the office).
   *  Kept on the tab only; not sent to the backend. */
  fallback?: AddressFallback;
}

/** See `SshConnectParams.fallback`. */
export interface AddressFallback {
  addresses: { host: string; port: number; routed: boolean; label: string; index: number; viaSessionId?: string; wireguardId?: string; tunnelOnly?: boolean }[];
  /** The hops of addresses that go through another saved session, by
   *  that session's id. */
  viaChains?: Record<string, JumpHostConnectParams[]>;
  /** The session's route, for addresses that go through it. */
  jumpChain?: JumpHostConnectParams[];
  proxy?: ProxyConfig;
  sessionPort: number;
  /** Check which answer before trying them; off: silent, in order. */
  check?: boolean;
}

export interface ConnectionInfo {
  id: string;
  host: string;
  port: number;
  username: string;
}

/** Settings → Appearance → Session logging, in the shape the backend reads. */
export interface SessionLogConfig {
  mode: 'printable' | 'all';
  /** Empty means the default folder (see sessionLogDefaultDir). */
  folder: string;
  /** PuTTY placeholders: &H &P &Y &M &D &T, plus &S for the session name. */
  name: string;
  /** The saved session's name for &S; empty for a quick connect. */
  session: string;
  append: boolean;
  header: boolean;
  maskSecrets: boolean;
  patterns: string[];
}

export async function sessionLogDefaultDir(): Promise<string> {
  return invoke<string>('session_log_default_dir');
}

export function sessionLogFolderExists(folder: string): Promise<boolean> {
  return invoke<boolean>('session_log_folder_exists', { folder });
}

/** A terminal's file log, while it is writing or paused. */
export interface SessionLogStatus {
  path: string;
  paused: boolean;
}

export function sessionLogStatus(stream: string): Promise<SessionLogStatus | null> {
  return invoke<SessionLogStatus | null>('session_log_status', { stream });
}

export function sessionLogPause(stream: string, paused: boolean): Promise<SessionLogStatus | null> {
  return invoke<SessionLogStatus | null>('session_log_pause', { stream, paused });
}

/** Stops the log and closes its file; false when there was none. */
export function sessionLogStop(stream: string): Promise<boolean> {
  return invoke<boolean>('session_log_stop', { stream });
}

export async function sshConnect(params: SshConnectParams, signal?: AbortSignal): Promise<string> {
  signal?.throwIfAborted();
  // Without the tunnel when the person chose to connect straight.
  const wireguard = params.wireguard && (await ensureWireguard(params.wireguard)) ? params.wireguard : null;
  // A route through a saved SSH session that starts with a tunnel.
  if (!params.wireguard) await ensureSessionWireguard(params.sessionId, params.host, params.port);
  signal?.throwIfAborted();
  const cancel = () => { void sshDisconnect(params.id).catch(() => {}); };
  if (signal) {
    await invoke('ssh_prepare_connect', { id: params.id });
    if (signal.aborted) {
      cancel();
      signal.throwIfAborted();
    }
  }
  const connection = invoke<string>('ssh_connect', {
    id: params.id,
    prepared: !!signal,
    host: params.host,
    port: params.port,
    username: params.username,
    authMethod: params.authMethod,
    agentKey: params.agentKey ?? null,
    oneOffCredentialId: params.oneOffCredentialId ?? null,
    deploymentKeyTest: params.deploymentKeyTest === true,
    deploymentImmurokKey: params.deploymentImmurokKey ?? null,
    password: params.password,
    keyPath: params.keyPath,
    keyPassphrase: params.keyPassphrase,
    keyId: params.keyId ?? null,
    passwordRef: params.passwordRef ?? null,
    keyPassphraseRef: params.keyPassphraseRef ?? null,
    cols: params.cols,
    rows: params.rows,
    jumpChain: params.jumpChain ?? null,
    proxy: params.proxy ?? null,
    shell: params.shell?.trim() ? params.shell.trim() : null,
    injectColors: params.injectColors ?? null,
    showLoginMessage: params.showLoginMessage ?? null,
    sessionLog: params.sessionLog ?? null,
    tryAgentKeys: params.tryAgentKeys ?? null,
    sshOptions: params.sshOptions ?? null,
    sessionId: params.sessionId ?? null,
    tmux: params.tmux ?? null,
    x11Desktop: params.x11Desktop ?? null,
    terminal: params.terminal ?? null,
    wireguard,
  });
  signal?.addEventListener('abort', cancel, { once: true });
  try {
    const id = await connection;
    if (signal?.aborted) {
      // The connect may have completed before the disconnect reached native code.
      cancel();
      signal.throwIfAborted();
    }
    return id;
  } finally {
    signal?.removeEventListener('abort', cancel);
  }
}

/** Which addresses answer from here: a plain TCP connect to each, all at
 *  once. Milliseconds per address, or null when it did not answer. */
export async function sshProbeAddresses(targets: { host: string; port: number }[], timeoutMs = 1500): Promise<(number | null)[]> {
  return invoke<(number | null)[]>('ssh_probe_addresses', { targets, timeoutMs });
}

/** What the tmux picker chose while connection `id` opened: a name, null
 *  for no tmux; undefined when nothing was asked. */
export async function sshTmuxChosen(id: string): Promise<string | null | undefined> {
  const r = await invoke<{ name: string | null } | null>('ssh_tmux_chosen', { connectionId: id });
  return r ? r.name : undefined;
}

/** The server's tmux sessions, on a tab's connection. */
export async function sshTmuxList(connectionId: string, tool?: TmuxTool): Promise<TmuxListed[]> {
  return invoke<TmuxListed[]>('ssh_tmux_list', { connectionId, tool: tool ?? null });
}

/** The tmux start script, for a WSL tab to run with `wsl.exe -e sh -c`. */
export async function tmuxStartScript(start: TmuxStart): Promise<string> {
  return invoke<string>('tmux_start_script', { start });
}

/** The windows of a tab's tmux session, as its view sees them. */
export async function sshTmuxWindows(connectionId: string, start: TmuxStart): Promise<TmuxWindow[]> {
  return invoke<TmuxWindow[]>('ssh_tmux_windows', { connectionId, name: start.name, view: start.view ?? '' });
}

/** Switch, rename, close or open a window in a tab's tmux view; a new
 *  window runs `shell`, the session's login shell, as the first one does. */
export async function sshTmuxWindow(connectionId: string, start: TmuxStart, op: TmuxWindowOp, shell?: string | null): Promise<void> {
  return invoke('ssh_tmux_window', { connectionId, name: start.name, view: start.view ?? '', op, shell: shell ?? null });
}

/** End a tab's tmux session for good, with the ones other tabs joined it as. */
export async function sshTmuxKill(connectionId: string, name: string, tool?: TmuxTool): Promise<void> {
  return invoke('ssh_tmux_kill', { connectionId, name, tool: tool ?? null });
}

export async function sshSend(connectionId: string, data: number[]): Promise<void> {
  return invoke('ssh_send', { connectionId, data });
}

/** Signal the backend that this terminal's data listener is attached, so it
 *  flushes buffered output (motd/banner) emitted before mount. */
export async function sshReady(connectionId: string): Promise<void> {
  return invoke('ssh_ready', { connectionId });
}

/** Host-key verification request emitted by the backend (`ssh-hostkey-prompt`). */
export interface HostKeyPrompt {
  promptId: string;
  host: string;
  port: number;
  fingerprint: string;
  keyType: string;
  /** true = the stored key changed (possible MITM); false = unknown host (TOFU). */
  changed: boolean;
  oldFingerprint?: string | null;
  /** VisualHostKey: the key's randomart. */
  randomart?: string | null;
  /** VerifyHostKeyDNS: whether a matching SSHFP record was found. */
  dnsMatch?: boolean | null;
  /** Where Accept and save keeps the key: with the saved session (synced)
   *  or in this device's own list. */
  saveTo?: 'session' | 'device';
}

/** Report the user's answer to a host-key prompt: Don't connect
 *  (`accept` false), Accept once (`save` false) or Accept and save. */
export async function sshHostkeyResponse(promptId: string, accept: boolean, save = true): Promise<void> {
  return invoke('ssh_hostkey_response', { promptId, accept, save });
}

export async function sshResize(connectionId: string, cols: number, rows: number): Promise<void> {
  return invoke('ssh_resize', { connectionId, cols, rows });
}

export async function sshDisconnect(connectionId: string): Promise<void> {
  return invoke('ssh_disconnect', { connectionId });
}

export async function sshListConnections(): Promise<ConnectionInfo[]> {
  return invoke<ConnectionInfo[]>('ssh_list_connections');
}

/** What a connection's key exchange settled on. The MACs are empty for a
 *  cipher that carries its own (GCM, ChaCha20-Poly1305). */
export interface NegotiatedAlgorithms {
  kex: string;
  host_key: string;
  cipher: string;
  mac_out: string;
  mac_in: string;
  compression_out: string;
  compression_in: string;
}

/** `null` before the first key exchange, or on a shared (ControlMaster) connection. */
export async function sshConnectionAlgorithms(connectionId: string): Promise<NegotiatedAlgorithms | null> {
  return invoke<NegotiatedAlgorithms | null>('ssh_connection_algorithms', { connectionId });
}

export async function sshDetectOs(connectionId: string): Promise<string> {
  return invoke<string>('ssh_detect_os', { connectionId });
}

export type KeyFileKind = 'private_key' | 'public_key' | 'not_a_key' | 'not_found';

export interface KeyCandidate {
  path: string;
  name: string;
  algo?: string | null;
}

export interface KeyFileInfo {
  path: string;
  kind: KeyFileKind;
  algo?: string | null;
  comment?: string | null;
  encrypted: boolean;
  suggestedPrivateKey?: KeyCandidate | null;
  siblingPrivateKeys: KeyCandidate[];
}

/** Inspect a key-file path to detect wrong-file selections (e.g. a public key)
 *  and surface private-key suggestions from the same folder. */
export async function inspectKeyFile(path: string): Promise<KeyFileInfo> {
  return invoke<KeyFileInfo>('inspect_key_file', { path });
}

/** Where X11 forwarding stands for a connection (see src-tauri/src/ssh/x11.rs). */
export type X11State = 'unavailable' | 'failed' | 'waiting' | 'refused' | 'on' | 'expired';

export interface X11Status {
  state: X11State;
  trusted: boolean;
  /** ForwardX11Timeout of untrusted forwarding; null for no limit. */
  timeoutSecs: number | null;
  remainingSecs: number | null;
  /** The display on this computer windows go to. */
  display: string | null;
  /** Why it is unavailable or failed. */
  reason: string | null;
  /** Windows refused because the timeout ran out. */
  expiredRefusals: number;
  /** Why the last window could not be shown. */
  lastError: string | null;
}

/** X11 forwarding on the connection; null when the session does not ask for it. */
export async function sshX11Status(connectionId: string): Promise<X11Status | null> {
  return invoke<X11Status | null>('ssh_x11_status', { connectionId });
}

/** What the server needs for X11 forwarding, read over the connection. */
export interface X11ServerReport {
  /** The check ran (the server has a POSIX shell). */
  ran: boolean;
  os: string;
  xauth: string | null;
  x11Forwarding: string | null;
  x11UseLocalhost: string | null;
  fromSshdT: boolean;
  unreadable: string[];
  matchBlocks: boolean;
}

export async function sshX11ServerCheck(connectionId: string): Promise<X11ServerReport> {
  return invoke<X11ServerReport>('ssh_x11_server_check', { connectionId });
}

/** An X program started from a tab with "Run X application…". */
export interface XApp {
  id: number;
  command: string;
  /** Unix time, ms. */
  started: number;
  running: boolean;
  exitCode: number | null;
  /** The end of what it printed. */
  output: string;
}

/** Starts an X program on the tab's connection, without a shell. */
export async function sshX11Run(connectionId: string, command: string): Promise<XApp> {
  return invoke<XApp>('ssh_x11_run', { connectionId, command });
}

export async function sshX11Apps(connectionId: string): Promise<XApp[]> {
  return invoke<XApp[]>('ssh_x11_apps', { connectionId });
}

export async function sshX11AppStop(connectionId: string, id: number): Promise<boolean> {
  return invoke<boolean>('ssh_x11_app_stop', { connectionId, id });
}

export async function sshX11AppsClear(connectionId: string): Promise<void> {
  return invoke('ssh_x11_apps_clear', { connectionId });
}
