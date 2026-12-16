<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import { AuthError, finishSignIn, isCallback, signIn, signOut, signedIn } from './lib/auth';
	import { ApprovalError, Request, TRANSFER, type Transfer } from './lib/approval';
	import * as store from './lib/store';
	import { load, openView, unlock, type VaultView } from './lib/vault';
	import { readerError, type WebIdentity } from './lib/wasm';
	import { setPersonalLogins, setSavedKeys, wasm, WebK8s } from './lib/ssh';
	import { setClusters, type K8sCluster } from './lib/https';
	import ClusterList from './ClusterList.svelte';
	import UnlockKeys from './UnlockKeys.svelte';
	import { lockedKeys, setKeysUnlockEnabled, type LockedKey } from './lib/unlocked-keys';
	import icon from '../../static/app-icon.png';
	import SessionView from './SessionView.svelte';
	import BroadcastBar from './BroadcastBar.svelte';
	import { broadcastTargets, broadcastWhenOpen, stopBroadcast } from './lib/broadcast.svelte';
	import { BROADCAST_ICON } from '#lib/terminal/broadcast.js';
	import * as split from '#lib/terminal/split.js';
	import SessionTree from './SessionTree.svelte';
	import type { Found } from './lib/route';
	import type { CredentialFolder, Folder, Session } from './lib/vault';
	import { vaultLabel, type Action, type BulkAction, type Picked, type Target, type VaultTab } from './lib/tree';
	import { applyPatch, credentialFolderChange, newCredentialFolder, folderMoveChange, moveToFolder, orderChanges, planVaultMove, undoVaultMove, vaultMoveWrites, vaultMoveWritten, sessionChange as sessionRecord, type BulkPatch } from './lib/bulk';
	import BulkEditor from './BulkEditor.svelte';
	import CredentialFolderEditor from './CredentialFolderEditor.svelte';
	import MoveToVault from './MoveToVault.svelte';
	import SessionCompare from './SessionCompare.svelte';
	import RunCommand from './RunCommand.svelte';
	import QuickConnect from './QuickConnect.svelte';
	import { noteSessionUsed } from '#lib/state/recents.svelte.js';
	import type { Change } from './lib/edit';
	import type { FolderFields } from './FolderEditor.svelte';
	import VaultPanel from './VaultPanel.svelte';
	import CredentialList from './CredentialList.svelte';
	import { EditError, baseWithout, deleteChange, folderChange, newId, personalLoginChange, readRecords, sessionChange, unclearWrite, trashChange, write, type MyLogin } from './lib/edit';
	import { fetchPrefs, prefs, resetPrefs, usePrefs } from './lib/prefs.svelte';
	import { setHistorySource } from './lib/history.svelte';
	import { folderColorCss } from '#lib/data/palette.js';
	import { resolveTabColor, type TabColorFolder } from '#lib/sessions/tab-colors.js';
	import SessionEditor from './SessionEditor.svelte';
	import FolderEditor from './FolderEditor.svelte';
	import PrefsPanel from './PrefsPanel.svelte';
	import { install, promptInstall } from './lib/install.svelte';
	import Toasts from './Toasts.svelte';
	import { onTabRequest, type TabRequest } from './lib/open-tab';
	import { savedSessionId } from './lib/https';
	import { BMC_VNC_PORT, bmcConsoleSession, bmcVncSession } from '#lib/sessions/bmc-console.js';
	import type { ProxmoxConsole } from '#lib/ipc/proxmox.js';

	type Stage = 'loading' | 'signed-out' | 'approve' | 'locked' | 'open';

	/** Lock when hidden waits this long (a file picker, a glance at another app). */
	const HIDDEN_GRACE_MS = 15_000;

	let stage = $state<Stage>('loading');
	let error = $state('');
	let busy = $state(false);

	let request: Request | null = null;
	let code = $state('');
	let requested = $state(false);
	let poll: ReturnType<typeof setTimeout> | undefined;

	let transfer: Transfer | null = null;
	let password = $state('');
	let identity: WebIdentity | null = null;
	let vaults = $state<VaultView[]>([]);
	let search = $state('');
	/** The sidebar's list: sessions or saved credentials (as the app's tabs). */
	let listTab = $state<'sessions' | 'credentials' | 'k8s'>('sessions');
	/** The saved Kubernetes clusters, with the server and user their
	 *  kubeconfigs name. */
	let clusters = $state<K8sCluster[]>([]);
	interface Attempt { id: string; name: string }
	interface Tab {
		/** Keep the disconnected terminal mounted until its replacement opens. */
		current?: Attempt;
		pending?: Attempt;
		reconnectError?: string;
		key: number;
		/** The saved session's id, for the list's marks. */
		session: string;
		vaultId?: string;
		title: string;
		found: Found;
		/** The tab's colour (the app's tab colours), if any. */
		color: string | null;
		/** A Proxmox console of the session (its own tab holds the login). */
		consoleOf?: { kind: 'vnc' | 'term'; target: ProxmoxConsole };
		/** Typed once logged in (a BMC's serial console command). */
		afterLogin?: string;
	}
	let tabs = $state<Tab[]>([]);
	/** The tab showing; null: the session list. */
	let active = $state<number | null>(null);
	let nextKey = 1;
	let idle: ReturnType<typeof setTimeout> | undefined;
	let lastActivity = Date.now();
	let hiddenAt = 0;
	/** Unlocking: the vault is open but not shown until preferences are known. */
	let opening = false;
	/** The longest the page was hidden during that, then back. */
	let hiddenWhileOpening = 0;
	/** Each unlock's number; Lock and Forget this browser move it on. */
	let unlockAttempt = 0;
	let hiddenTimer: ReturnType<typeof setTimeout> | undefined;

	/** The dialog over the page: a session or folder being edited, or the preferences. */
	type Dialog =
		| { kind: 'session'; vault: VaultView; session: Session | null; folderId: string | null; duplicate: boolean }
		| { kind: 'folder'; vault: VaultView; folder: Folder | null; parentId: string | null }
		| { kind: 'prefs' }
		| { kind: 'bulk'; picked: Picked[] }
		| { kind: 'cred-folder'; vault: VaultView; folder: CredentialFolder | null; parentId: string | null }
		| { kind: 'vault-move'; picked: Picked[] }
		| { kind: 'compare'; picked: Picked[] }
		| { kind: 'run'; picked: Picked[]; tag: string }
		| { kind: 'quick' }
		| { kind: 'open-all'; picked: Picked[]; from: { tag: string } | { folder: string }; broadcast: boolean }
		| { kind: 'vault'; vaultId: string; tab: VaultTab; edit?: string | null; folderId?: string | null }
		| { kind: 'unlock-keys'; keys: LockedKey[] };
	let dialog = $state<Dialog | null>(null);
	/** What a change did, for a moment (as the app's toasts). */
	let notice = $state('');
	let noticeTimer: ReturnType<typeof setTimeout> | undefined;
	function tell(text: string) {
		notice = text;
		clearTimeout(noticeTimer);
		noticeTimer = setTimeout(() => (notice = ''), 6000);
	}

	function authMessage(e: unknown): string {
		if (e instanceof ApprovalError) return t(e.key);
		if (e instanceof AuthError) return t(`web.auth_${e.code}`);
		return t('web.error');
	}

	async function route() {
		error = '';
		if (!(await signedIn())) {
			stage = 'signed-out';
			return;
		}
		transfer = (await store.get<Transfer>(TRANSFER)) ?? null;
		stage = transfer ? 'locked' : 'approve';
	}

	onMount(() => {
		(async () => {
			try {
				if (isCallback()) await finishSignIn();
			} catch (e) {
				error = authMessage(e);
			}
			const shown = error;
			await route();
			if (shown) error = shown;
		})();
		// Capture: the terminal stops keydown from bubbling, and typing in a
		// session must keep the page from locking.
		const activity = () => armIdle();
		for (const name of ['pointerdown', 'keydown']) addEventListener(name, activity, true);
		document.addEventListener('visibilitychange', visibility);
		// A file dropped outside the file browser would make the browser
		// open it in place of the page, ending every session.
		const keepPage = (event: DragEvent) => {
			if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
		};
		addEventListener('dragover', keepPage);
		addEventListener('drop', keepPage);
		onTabRequest(openRequested);
		// The split shows with room for it; below, the focused pane alone.
		const resized = () => (wide = innerWidth >= split.SPLIT_MIN_WIDTH);
		addEventListener('resize', resized);
		return () => {
			onTabRequest(null);
			for (const name of ['pointerdown', 'keydown']) removeEventListener(name, activity, true);
			removeEventListener('dragover', keepPage);
			removeEventListener('drop', keepPage);
			removeEventListener('resize', resized);
			document.removeEventListener('visibilitychange', visibility);
			clearTimeout(poll);
			clearTimeout(idle);
			clearTimeout(hiddenTimer);
		};
	});

	/** Install as an app: the browser's prompt, or (iOS) the steps for it. */
	async function onInstall() {
		if (!(await promptInstall())) tell(t('web.install_ios'));
	}

	async function onSignIn() {
		busy = true;
		await signIn().catch((e) => {
			error = authMessage(e);
			busy = false;
		});
	}

	/** Sign out of the account here for good: the device is revoked and
	 *  everything the page kept is deleted, so the next sign-in needs a new
	 *  approval. (Sign out in the header only locks.) */
	async function forgetBrowser() {
		if (stage === 'locked' || stage === 'open') {
			if (!confirm(t('web.forget_browser_confirm'))) return;
		}
		lock();
		await request?.cancel();
		request = null;
		await signOut();
		stage = 'signed-out';
	}

	async function requestAccess() {
		error = '';
		busy = true;
		try {
			request = await Request.start();
			requested = true;
			code = '';
			step();
		} catch (e) {
			fail(e);
		} finally {
			busy = false;
		}
	}

	function step() {
		poll = setTimeout(async () => {
			const current = request;
			if (!current) return;
			try {
				const state = await current.poll();
				if (current !== request) return;
				code = state.code ?? '';
				if (state.done) {
					request = null;
					requested = false;
					await route();
					return;
				}
				step();
			} catch (e) {
				if (current === request) fail(e);
			}
		}, 2000);
	}

	function fail(e: unknown) {
		error = authMessage(e);
		void request?.cancel();
		request = null;
		requested = false;
		if (e instanceof AuthError && e.code === 'signed_out') stage = 'signed-out';
	}

	async function cancelRequest() {
		clearTimeout(poll);
		await request?.cancel();
		request = null;
		requested = false;
		code = '';
	}

	async function onUnlock(event: SubmitEvent) {
		event.preventDefault();
		if (!transfer || !password) return;
		// Lock or Forget this browser meanwhile ends this attempt: nothing it
		// opened is shown, and what it holds is dropped. Numbered before the
		// first wait, and checked after every one.
		const attempt = ++unlockAttempt;
		const current = () => attempt === unlockAttempt;
		error = '';
		busy = true;
		// Time hidden counts from here (the button was just used, so visible).
		opening = true;
		hiddenAt = document.hidden ? Date.now() : 0;
		hiddenWhileOpening = 0;
		let me: WebIdentity | null = null;
		const drop = () => {
			me?.free();
			me = null;
			// Preferences it applied, unless a newer unlock has shown its own.
			if (!identity) resetPrefs();
		};
		// Let the page paint "Unlocking..." before Argon2id holds the thread.
		await new Promise((resolve) => setTimeout(resolve, 30));
		if (!current()) {
			busy = false;
			return;
		}
		try {
			me = await unlock(transfer, password);
			if (!current()) return drop();
			password = '';
			const loaded = await load(me, transfer);
			if (!current()) return drop();
			// The synced Lock when hidden must be known before the vault shows;
			// the preferences are applied only once this attempt still counts.
			const fetched = await fetchPrefs();
			if (!current()) return drop();
			await usePrefs(fetched);
			if (!current()) return drop();
			// Time hidden while unlocking, up to now (drop resets the preferences).
			const hiddenFor = Math.max(hiddenWhileOpening, document.hidden && hiddenAt ? Date.now() - hiddenAt : 0);
			if (prefs.lockWhenHidden && hiddenFor >= HIDDEN_GRACE_MS) return drop();
			opening = false;
			identity = me;
			me = null;
			vaults = loaded;
			const personal = vaults.find((v) => v.personal && !v.error);
			setHistorySource(personal ? { identity, vaultId: personal.id } : null);
			keepKeys();
			stage = 'open';
			armIdle();
			// Still hidden: the rest of the grace, counted from hiding.
			armHiddenLock();
		} catch (e) {
			if (current()) {
				const code = readerError(e);
				error = code === 'wrong_password' ? t('web.wrong_password') : authMessage(e);
			}
			drop();
		} finally {
			if (current()) opening = false;
			busy = false;
		}
	}

	/** Unlock credential keys at start (synced setting): the keys found
	 *  to ask for, waiting until no other dialog is open. */
	let pendingKeys = $state<LockedKey[] | null>(null);
	/** Bumped by locking and by the setting going off: a scan or a queue
	 *  from before is dropped. */
	let keysRound = 0;

	/** Find the saved credentials' keys that need a passphrase now. */
	async function askKeys() {
		setKeysUnlockEnabled(prefs.unlockKeysAtStart);
		if (!prefs.unlockKeysAtStart) return;
		const personal = vaults.find((v) => v.personal && !v.error);
		const keys = new Map((personal?.sshKeys ?? []).map((k) => [k.id, k]));
		const credentials = vaults.filter((v) => !v.error).flatMap((v) => [...v.credentials.values()]);
		const round = keysRound;
		const attempt = unlockAttempt;
		const locked = await lockedKeys(credentials, keys, personal?.defaultKey ?? null).catch(() => []);
		// Locked again meanwhile, or the setting went off: not any more.
		if (round !== keysRound || attempt !== unlockAttempt || stage !== 'open' || !prefs.unlockKeysAtStart) return;
		pendingKeys = locked.length ? locked : null;
	}

	// The setting changed (here or on another device): on asks now, off
	// forgets what was kept and drops questions not asked yet.
	let keysSetting = false;
	$effect(() => {
		const on = stage === 'open' && prefs.unlockKeysAtStart;
		if (on === keysSetting) return;
		keysSetting = on;
		if (on) void askKeys();
		else {
			keysRound++;
			pendingKeys = null;
			if (dialog?.kind === 'unlock-keys') dialog = null;
			if (stage === 'open') setKeysUnlockEnabled(false);
		}
	});

	// The questions wait while another dialog is open, and show once it closes.
	$effect(() => {
		if (pendingKeys && !dialog && stage === 'open' && prefs.unlockKeysAtStart) {
			const keys = pendingKeys;
			pendingKeys = null;
			dialog = { kind: 'unlock-keys', keys };
		}
	});

	/** The imported SSH keys sessions name by id (the personal vault's). */
	function keepKeys() {
		const personal = vaults.find((v) => v.personal);
		setSavedKeys(new Map((personal?.sshKeys ?? []).map((k) => [k.id, k])), personal?.defaultKey ?? null);
		setPersonalLogins(personal?.credentials ?? new Map(), personal?.loginChoices ?? new Map());
		void keepClusters(personal?.clusters ?? []);
	}

	/** The clusters the app's DevOps page saved, for the Kubernetes tab. */
	/** Bumped by every load and by locking: a load that finishes after a
	 *  newer one, or after the vaults locked, keeps nothing. */
	let clusterLoad = 0;

	async function keepClusters(saved: NonNullable<VaultView['clusters']>) {
		const load = ++clusterLoad;
		let list: K8sCluster[] = saved.map((c) => ({ ...c, server: '', user: '' }));
		if (list.length) {
			try {
				await wasm();
				list = list.map((c) => {
					try {
						const found = (WebK8s.contexts(c.kubeconfig) as { contexts: { name: string; server: string; user: string }[] }).contexts.find((x) => x.name === c.context);
						return found ? { ...c, server: found.server, user: found.user } : c;
					} catch {
						return c;
					}
				});
			} catch {
				/* listed without servers */
			}
		}
		if (load !== clusterLoad || !identity) return;
		clusters = list;
		setClusters(list);
		if (!list.length && listTab === 'k8s') listTab = 'sessions';
	}

	/** A saved cluster in a tab of its own, through its route. */
	function openCluster(c: K8sCluster) {
		let host = '';
		let port = 443;
		try {
			({ host, port } = WebK8s.server(c.kubeconfig, c.context) as { host: string; port: number });
		} catch (e) {
			error = String(e);
			return;
		}
		// "Connect through" wins; an SSH session route is the same as one step.
		const route = c.through ?? (c.route.kind === 'session' && c.route.sessionId ? [{ type: 'ssh', session_id: c.route.sessionId }] : []);
		const raw = { id: c.id, kind: 'k8s', name: c.name, host, port, route };
		const same = tabs.filter((tab) => tab.session === c.id).length;
		const key = nextKey++;
		tabs.push({ key, session: c.id, title: same ? `${c.name} (${same + 1})` : c.name, found: { raw, credentials: new Map(), folders: new Map() }, color: null });
		active = key;
	}

	/** A vault's own page (credentials, SSH keys, Trash, tag looks). The
	 *  personal vault by default, else the first that opened. */
	function openVaultPage(tab: VaultTab, vault?: VaultView, edit?: string | null, folderId?: string | null) {
		const target = vault ?? vaults.find((v) => v.personal && !v.error) ?? vaults.find((v) => !v.error);
		if (target) dialog = { kind: 'vault', vaultId: target.id, tab, edit, folderId };
	}

	/** A vault's folders as saved, by id: a session takes its folder's credential. */
	function folderMap(vault: VaultView): Map<string, Record<string, any>> {
		return new Map(vault.folders.map((f) => [f.id, f.raw ?? { id: f.id, parent_id: f.parent_id }]));
	}

	async function reload() {
		if (!identity || !transfer) return;
		busy = true;
		error = '';
		try {
			const before = vaults;
			let kept = false;
			// A vault that opened before but could not be downloaded now (a
			// proxy or network fault) stays as it was, with a notice, instead
			// of disappearing or turning empty.
			const me = identity;
			const loaded = await load(me, transfer);
			// A lock or a completed save supersedes a refresh still in flight.
			if (identity !== me || vaults !== before) return;
			vaults = loaded.map((v) => {
				const old = v.error === 'web.vault_download_failed' ? before.find((o) => o.id === v.id && !o.error) : undefined;
				if (old) kept = true;
				return old ?? v;
			});
			keepKeys();
			if (kept) error = t('web.vault_refresh_failed');
		} catch (e) {
			error = authMessage(e);
		} finally {
			busy = false;
		}
	}

	function lock() {
		// Ends an unlock still in progress (see onUnlock).
		unlockAttempt++;
		opening = false;
		clearTimeout(idle);
		clearTimeout(hiddenTimer);
		tabs = [];
		active = null;
		layout = null;
		stopBroadcast();
		setHistorySource(null);
		identity?.free();
		identity = null;
		vaults = [];
		setSavedKeys(new Map(), null);
		setPersonalLogins(new Map(), new Map());
		setKeysUnlockEnabled(false);
		keysRound++;
		pendingKeys = null;
		clusterLoad++;
		clusters = [];
		setClusters([]);
		search = '';
		dialog = null;
		resetPrefs();
		if (stage === 'open') stage = 'locked';
	}

	/** The synced Auto-lock time; a browser locks after an hour at most. */
	function idleMs(): number {
		const minutes = prefs.autoLockMinutes > 0 ? prefs.autoLockMinutes : 60;
		return Math.min(minutes, 60) * 60_000;
	}

	function armIdle() {
		lastActivity = Date.now();
		clearTimeout(idle);
		if (identity) idle = setTimeout(lock, idleMs());
	}
	// A changed (or just loaded) Auto-lock time counts from now.
	$effect(() => {
		void prefs.autoLockMinutes;
		armIdle();
	});

	/** Lock when hidden, counted from when the page was hidden: on hiding,
	 *  and again once a vault opened (and its preferences loaded) while hidden. */
	function armHiddenLock() {
		clearTimeout(hiddenTimer);
		if (!identity || opening || !prefs.lockWhenHidden || !document.hidden || !hiddenAt) return;
		const left = HIDDEN_GRACE_MS - (Date.now() - hiddenAt);
		hiddenTimer = setTimeout(() => document.hidden && identity && lock(), Math.max(0, left));
	}

	/** Time in the background: timers may not run there (phones), so the
	 *  way back checks it too. Lock when hidden locks after a short grace. */
	function visibility() {
		clearTimeout(hiddenTimer);
		if (document.hidden) {
			// Kept also while unlocking: the vault may open behind the tab.
			hiddenAt = Date.now();
			armHiddenLock();
			return;
		}
		if (!identity || opening) {
			// Back while unlocking: keep the longest time away until the
			// synced setting is known (onUnlock checks it).
			if (opening && hiddenAt) hiddenWhileOpening = Math.max(hiddenWhileOpening, Date.now() - hiddenAt);
			hiddenAt = 0;
			return;
		}
		const now = Date.now();
		if ((prefs.lockWhenHidden && hiddenAt && now - hiddenAt >= HIDDEN_GRACE_MS) || now - lastActivity >= idleMs()) {
			lock();
		} else {
			armIdle();
		}
		hiddenAt = 0;
	}

	/** A saved session by id in any open vault, with its vault's credentials. */
	function lookup(id: string): Found | undefined {
		return lookupFrom(null)(id);
	}

	/** Saved sessions by id, those of `first` before other vaults' (a route
	 *  step names a session of its own vault; ids may repeat across vaults). */
	function lookupFrom(first: VaultView | null): (id: string) => Found | undefined {
		return (id) => {
			for (const vault of first ? [first, ...vaults.filter((v) => v.id !== first.id)] : vaults) {
				const s = vault.sessions.find((x) => x.id === id);
				if (s) return { raw: s.raw, credentials: vault.credentials, folders: folderMap(vault) };
			}
			return undefined;
		};
	}

	/** The one saved session picked, in its own vault: what runs is what was shown. */
	function foundOf(p: Picked): Found {
		return { raw: p.session.raw, credentials: p.vault.credentials, folders: folderMap(p.vault) };
	}

	/** A session's tab colour, as the app picks it: its own, its folders',
	 *  then (as the Tab colours setting says) folder icons and tags. */
	function tabColor(session: Session, vault: VaultView): string | null {
		const folders = new Map<string, TabColorFolder>(
			vault.folders.map((f) => [f.id, { id: f.id, parent_id: f.parent_id, tab_color: f.raw?.tab_color ?? null, color: f.color ?? null }])
		);
		// The vault's own tag looks first, then the account's.
		const looks = [...vault.tagStyles, ...(vaults.find((v) => v.personal)?.tagStyles ?? [])];
		const tagColor = (tags: readonly string[]) => {
			for (const tag of tags) {
				const look = looks.find((l) => l.name.toLowerCase() === tag.toLowerCase());
				const css = look?.color ? (folderColorCss(look.color) ?? (/^#[0-9a-f]{6}$/i.test(look.color) ? look.color : undefined)) : undefined;
				if (css) return { css, tag };
			}
			return null;
		};
		return resolveTabColor({ tab_color: session.raw.tab_color, folder_id: session.folderId, tags: session.tags }, folders, prefs.tabColors, tagColor)?.css ?? null;
	}

	function openTab(session: Session, vault: VaultView, focus = true): number {
		// By id: the tab keeps a proxied copy, never the same object.
		const same = tabs.filter((tab) => tab.session === session.id).length;
		const key = nextKey++;
		tabs.push({
			key,
			session: session.id,
			vaultId: vault.id,
			title: same ? `${session.name} (${same + 1})` : session.name,
			found: { raw: session.raw, credentials: vault.credentials, folders: folderMap(vault) },
			color: tabColor(session, vault)
		});
		// For the list's Recent and its Recently used sort (this browser only).
		noteSessionUsed(session.id);
		if (focus) selectTab(key);
		return key;
	}

	/** Quick Connect: a host that is not saved, in a tab of its own. */
	function openQuick(raw: Record<string, any>) {
		dialog = null;
		const key = nextKey++;
		tabs.push({ key, session: raw.id, title: raw.name, found: { raw, credentials: new Map(), folders: new Map() }, color: null });
		selectTab(key);
	}

	// ---- Open all (a tag's or a folder's sessions), Run a command, Compare ----

	function askOpenAll(picked: Picked[], from: { tag: string } | { folder: string }) {
		if (!picked.length) {
			if ('tag' in from) tell(t('tags.open_none', { tag: from.tag }));
			return;
		}
		dialog = { kind: 'open-all', picked, from, broadcast: false };
	}

	function openAll(picked: Picked[], broadcast: boolean) {
		dialog = null;
		const keys = picked.map((p, i) => openTab(p.session, p.vault, i === picked.length - 1));
		if (broadcast) broadcastWhenOpen(keys.map((k) => keyOf(k)));
	}

	function askRun(picked: Picked[], tag: string) {
		if (!picked.length) {
			if (tag) tell(t('tags.run_none', { tag }));
			return;
		}
		dialog = { kind: 'run', picked, tag };
	}

	/** Records for the list's order (Move up/down, a folder's sort, Sort by name once). */
	async function saveOrder(vault: VaultView, changes: Change[]) {
		error = '';
		try {
			await change(vault, changes);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	/** A tab a session's page asked for: a Proxmox console, or a server
	 *  management session's text console, SSH or VNC (to its controller). */
	function openRequested(r: TabRequest) {
		// Pages name their tab (lib/https.ts tabKey); the list, the saved session.
		const saved = savedSessionId(r.sessionId);
		const base = lookup(saved);
		if (!base) return;
		const name: string = base.raw.name || base.raw.host || '';
		const key = nextKey++;
		if (r.kind === 'proxmox-console') {
			tabs.push({ key, session: saved, title: r.title, found: base, color: null, consoleOf: r.console });
		} else if (r.kind === 'bmc-console') {
			const raw = bmcConsoleSession(base.raw as any, r.port) as unknown as Record<string, any>;
			const title = `${name} · ${r.command ? t('bmc.text_console') : t('bmc.ssh')}`;
			tabs.push({ key, session: saved, title, found: { ...base, raw }, color: null, afterLogin: r.command });
		} else {
			const vnc = base.raw.bmc?.vnc ?? {};
			const raw = bmcVncSession(base.raw as any, Number(vnc.port) || BMC_VNC_PORT, vnc.password ?? '') as unknown as Record<string, any>;
			// An iDRAC with SSL encryption on wraps VNC in TLS; its certificate
			// is the controller's own, so the ones trusted for it count.
			if (vnc.tls) raw.vnc = { encryption: 'tls', certs: Array.isArray(base.raw.bmc?.certs) ? base.raw.bmc.certs : [] };
			tabs.push({ key, session: saved, title: `${name} · VNC`, found: { ...base, raw }, color: null });
		}
		show(key);
	}

	// ---- Split view (the app's rules, #lib/terminal/split) -----------------
	// Tabs side by side, split any way. The tab views stay where they are in
	// the page (so their connections live on); the layout only places them.
	let layout = $state<split.Layout>(null);
	let wide = $state(innerWidth >= split.SPLIT_MIN_WIDTH);
	let area: HTMLDivElement | undefined = $state();
	const keyOf = (k: number | null) => (k === null ? '' : String(k));
	/** The split is on screen: there is room, and the tab in front is in it. */
	const splitShown = $derived(wide && !!layout && active !== null && split.contains(layout, keyOf(active)));
	const geo = $derived(splitShown ? split.geometry(layout) : { panes: [], dividers: [] });

	/**
	 * The terminal takes the keyboard only when a tab is chosen on purpose
	 * (tab bar, split, drop, close), never when focus or a click merely
	 * moves into a pane: that could be on one of the pane's own buttons.
	 */
	let focusAsk = $state({ key: -1, n: 0 });
	function show(key: number | null) {
		active = key;
		if (key !== null) focusAsk = { key, n: focusAsk.n + 1 };
	}

	/** A tab chosen in the bar: with a split on screen, it takes the focused pane. */
	function selectTab(key: number) {
		if (layout && active !== null && split.contains(layout, keyOf(active)) && !split.contains(layout, keyOf(key))) {
			layout = split.activate(layout, keyOf(active), keyOf(key));
		}
		show(key);
	}

	function splitPartner(key: number): string | null {
		return split.neighbour(tabs.map((tab) => keyOf(tab.key)), keyOf(key), split.leaves(layout));
	}

	function splitTab(key: number, dir: split.Direction) {
		const other = splitPartner(key);
		if (!other) return;
		layout = split.insert(splitShown ? layout : null, keyOf(key), other, split.sideOf(dir));
		show(key);
	}

	function leaveSplit(key: number) {
		const next = split.remove(layout, keyOf(key));
		layout = next.layout;
		if (active === key && next.focus) show(Number(next.focus));
	}

	/** Dragging a divider. */
	function dragDivider(event: PointerEvent, d: split.DividerRect) {
		const el = event.currentTarget as HTMLElement;
		el.setPointerCapture(event.pointerId);
		const move = (e: PointerEvent) => {
			const box = area?.getBoundingClientRect();
			if (!box || !layout) return;
			layout = split.setRatio(layout, d.path, split.ratioAt(d, (e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height));
		};
		const up = () => {
			el.removeEventListener('pointermove', move);
			el.removeEventListener('pointerup', up);
			el.removeEventListener('pointercancel', up);
		};
		el.addEventListener('pointermove', move);
		el.addEventListener('pointerup', up);
		el.addEventListener('pointercancel', up);
	}

	// A tab dragged from the bar onto the terminal area: beside a pane, in
	// it, or along a whole side, as the app does.
	const TAB_DRAG = 'application/x-reachercm-tab';
	let dragging = $state<string | null>(null);
	let drop = $state<split.Drop | null>(null);

	function dropFor(event: DragEvent): split.Drop | null {
		const box = area?.getBoundingClientRect();
		if (!box || !dragging) return null;
		return split.dropAt(splitShown ? layout : null, active !== null ? keyOf(active) : undefined, event.clientX - box.left, event.clientY - box.top, box.width, box.height);
	}

	function onDragOver(event: DragEvent) {
		if (!dragging || !wide) return;
		event.preventDefault();
		drop = dropFor(event);
	}

	function onDrop(event: DragEvent) {
		const id = dragging;
		const d = dropFor(event);
		dragging = null;
		drop = null;
		if (!id || !d || !wide) return;
		event.preventDefault();
		if (d.target === null) layout = split.insertAtEdge(layout, id, d.zone as split.Side);
		else if (d.zone === 'center') {
			if (splitShown && layout) layout = split.place(layout, d.target, id);
		} else layout = split.insert(splitShown ? layout : null, d.target, id, d.zone);
		show(Number(id));
	}

	const DROP_LABEL: Record<split.Zone, string> = {
		left: 'split.drop_left',
		right: 'split.drop_right',
		top: 'split.drop_up',
		bottom: 'split.drop_down',
		center: 'split.drop_here'
	};

	function closeTab(key: number) {
		const at = tabs.findIndex((tab) => tab.key === key);
		if (at < 0) return;
		tabs.splice(at, 1);
		const next = split.remove(layout, keyOf(key));
		layout = next.layout;
		if (active === key) show(next.focus ? Number(next.focus) : (tabs[Math.min(at, tabs.length - 1)]?.key ?? null));
	}

	/** Update only the vault that was written, including each step of a bulk edit. */
	async function change(vault: VaultView, changes: Parameters<typeof write>[2], prepare?: Parameters<typeof write>[3]) {
		if (!identity) throw new EditError('web.edit_unavailable');
		const me = identity;
		const path = vault.source?.path;
		const before = vaults.find((v) => v.source?.path === path);
		let saved: Uint8Array;
		try {
			saved = await write(me, vault, changes, prepare);
		} catch (e) {
			// The vault's key may have changed since the page read it: read the
			// vaults again so the next try uses the new one.
			// Another device changed the same record: show it as it is now.
			if (e instanceof EditError && (e.key === 'web.edit_rotation' || e.key === 'web.edit_conflict')) await reload();
			throw e;
		}
		if (identity !== me) return;
		// If another refresh or save replaced this view meanwhile, get the
		// authoritative version rather than painting an older response over it.
		if (!before || !vault.source || !vaults.includes(before)) return reload();
		try {
			const updated = openView(me, vault.id, vault.source, saved, vault.organization);
			vaults = vaults.map((v) => v === before ? updated : v);
			keepKeys();
		} catch {
			// Sync acknowledged the write. A display failure must never be
			// mistaken for a rejected write by cross-vault move recovery.
			await reload();
		}
	}

	async function onaction(action: Action, target: Target) {
		const { vault, session, folder } = target;
		error = '';
		try {
			switch (action) {
				case 'connect':
					if (session) openTab(session, vault);
					return;
				case 'edit':
				case 'duplicate':
					if (session) dialog = { kind: 'session', vault, session, folderId: session.folderId, duplicate: action === 'duplicate' };
					return;
				case 'new-session':
					dialog = { kind: 'session', vault, session: null, folderId: folder?.id ?? null, duplicate: false };
					return;
				case 'new-folder':
					dialog = { kind: 'folder', vault, folder: null, parentId: folder?.id ?? null };
					return;
				case 'rename':
					if (folder) dialog = { kind: 'folder', vault, folder, parentId: folder.parent_id };
					return;
				case 'credentials':
				case 'keys':
				case 'tags':
					dialog = { kind: 'vault', vaultId: vault.id, tab: action };
					return;
				case 'vault-trash':
					dialog = { kind: 'vault', vaultId: vault.id, tab: 'trash' };
					return;
				case 'trash':
					if (!session || !confirm(t('web.edit_trash_confirm', { name: session.name }))) return;
					await change(vault, [trashChange($state.snapshot(session.raw), session.recordId, session.folder)]);
					return;
				case 'delete-folder':
					if (!folder || !confirm(t('web.edit_delete_folder_confirm', { name: folder.name }))) return;
					await change(vault, [deleteChange(folder.recordId ?? folder.id)]);
					return;
			}
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	/** A clash with another device's change closes the editor, which shows
	 *  an old copy, and says so above the list read again. */
	async function closingOnConflict(save: () => Promise<void>) {
		try {
			await save();
		} catch (e) {
			if (!(e instanceof EditError && e.key === 'web.edit_conflict')) throw e;
			error = t(e.key);
		}
		dialog = null;
	}

	async function saveSession(vault: VaultView, raw: Record<string, any>, recordId: string, mine?: MyLogin) {
		await closingOnConflict(async () => {
			const personal = vaults.find((v) => v.personal);
			if (mine && personal && personal.id !== vault.id) {
				// The reader's own login goes in their own vault, never the shared one.
				// The shared session first: if it fails, nothing has changed.
				await change(vault, [sessionChange(raw, recordId)]);
				try {
					await change(personal, [personalLoginChange(mine.target, mine.credentialId)]);
				} catch {
					// The session is saved; say plainly that the login is not.
					error = t('web.edit_login_not_saved');
				}
			} else {
				await change(vault, [sessionChange(raw, recordId), ...(mine ? [personalLoginChange(mine.target, mine.credentialId)] : [])]);
			}
			// Apply the saved monitoring choice to this vault's open tabs only.
			// A session edited to point elsewhere must not enable probes on its old host.
			for (const tab of tabs) {
				const opened = tab.found.raw;
				if (tab.vaultId !== vault.id || tab.session !== raw.id) continue;
				if (opened.host === raw.host && (opened.port ?? 22) === (raw.port ?? 22)) {
					opened.monitoring = raw.monitoring ?? null;
				}
			}
		});
	}

	async function saveFolder(vault: VaultView, folder: Folder | null, fields: FolderFields, mine?: MyLogin) {
		const raw: Record<string, any> = folder ? { ...($state.snapshot(folder.raw) ?? {}) } : vault.personal ? {} : { vault_id: vault.id };
		const set = (key: string, value: string | null) => {
			if (value) raw[key] = value;
			else delete raw[key];
		};
		set('icon', fields.icon);
		set('color', fields.color);
		set('tab_color', fields.tabColor);
		set('credential_id', fields.credentialId);
		const next: Folder = folder
			? { ...folder, raw, name: fields.name, parent_id: fields.parentId }
			: { id: newId(), name: fields.name, parent_id: fields.parentId, raw };
		await closingOnConflict(async () => {
			const personal = vaults.find((v) => v.personal);
			if (mine && personal && personal.id !== vault.id) {
				// The folder first, then the reader's own login in their own vault.
				await change(vault, [folderChange(next)]);
				try {
					await change(personal, [personalLoginChange(mine.target, mine.credentialId)]);
				} catch {
					error = t('web.edit_login_not_saved');
				}
			} else {
				await change(vault, [folderChange(next), ...(mine ? [personalLoginChange(mine.target, mine.credentialId)] : [])]);
			}
		});
	}

	/** A folder of the Credentials list saved, as the app stores it. */
	async function saveCredentialFolder(
		vault: VaultView,
		folder: CredentialFolder | null,
		fields: { name: string; parentId: string | null; icon: string | null; color: string | null }
	) {
		const raw: Record<string, any> = folder ? { ...($state.snapshot(folder.raw) as Record<string, any>) } : newCredentialFolder(vault, fields.name, null);
		raw.name = fields.name;
		for (const [key, value] of [['parent_id', fields.parentId], ['icon', fields.icon], ['color', fields.color]] as const) {
			if (value) raw[key] = value;
			else delete raw[key];
		}
		await change(vault, [credentialFolderChange(raw, folder?.recordId ?? raw.id)]);
		dialog = null;
	}

	/** A saved session's previous passwords forgotten (Clear history). */
	async function clearSessionHistory(vault: VaultView, session: Session) {
		const raw = $state.snapshot(session.raw) as Record<string, any>;
		delete raw.password_history;
		await change(vault, [sessionChange(raw, session.recordId)]);
		// The editor stays open on its copy: its Save merges from one without the history.
		if (dialog?.kind === 'session') dialog = { ...dialog, vault: baseWithout(dialog.vault, session.recordId, 'password_history') };
	}

	/** The vault as it is now (after a write the page reads them again). */
	function fresh(id: string): VaultView | undefined {
		return vaults.find((v) => v.id === id);
	}

	/** Selected sessions grouped by vault. */
	function byVault(picked: Picked[]): Map<string, Picked[]> {
		const out = new Map<string, Picked[]>();
		for (const p of picked) out.set(p.vault.id, [...(out.get(p.vault.id) ?? []), p]);
		return out;
	}

	async function onbulk(action: BulkAction, picked: Picked[], folderId?: string | null) {
		error = '';
		if (!picked.length) return;
		try {
			switch (action) {
				case 'edit':
					dialog = { kind: 'bulk', picked };
					return;
				case 'vault':
					dialog = { kind: 'vault-move', picked };
					return;
				case 'move': {
					const vault = picked[0].vault;
					if (picked.some((p) => p.vault.id !== vault.id)) return;
					const changes = moveToFolder(picked.map((p) => p.session), folderId ?? null);
					if (changes.length) await change(vault, changes);
					return;
				}
				case 'trash': {
					const ask = picked.length === 1 ? t('web.edit_trash_confirm', { name: picked[0].session.name }) : t('web.bulk_trash_confirm', { count: String(picked.length) });
					if (!confirm(ask)) return;
					for (const list of byVault(picked).values()) {
						// The vault as the sessions were read from it (the merge's base).
						const vault = list[0].vault;
						await change(
							vault,
							list.map((p) => trashChange($state.snapshot(p.session.raw), p.session.recordId, p.session.folder))
						);
					}
					return;
				}
			}
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	/** The bulk editor's Save: each vault written once. */
	async function saveBulk(picked: Picked[], patch: BulkPatch) {
		let changed = 0;
		await closingOnConflict(async () => {
			for (const list of byVault(picked).values()) {
				// The vault as the sessions were read from it (the merge's base).
				const vault = list[0].vault;
				const changes = list
					.map((p) => ({ p, r: applyPatch($state.snapshot(p.session.raw) as Record<string, any>, patch, vault.folders, !vault.personal) }))
					.filter(({ r }) => r.changed)
					.map(({ p, r }) => sessionRecord(r.out, p.session.recordId));
				if (!changes.length) continue;
				await change(vault, changes);
				changed += changes.length;
			}
		});
		if (changed) tell(t('bulk.done_toast', { count: String(changed) }));
	}

	/**
	 * Sessions moved to another vault, as the app moves them: written into
	 * the target first, then taken out of each vault they were in. When a
	 * vault's write fails, that vault is read again: if the sessions left it
	 * anyway (the reply was lost), the move stands; if they are still there,
	 * their copies (and the credentials copied only for them) go out of the
	 * target again, as do those of the vaults not reached yet. When either
	 * side can't be read, nothing is taken out: a session in two vaults is
	 * better than in none, and the person is told to check.
	 */
	async function moveToVault(picked: Picked[], target: VaultView, folderId: string | null, copy: boolean) {
		if (!identity) throw new EditError('web.edit_unavailable');
		const me = identity;
		// As read when the move started: the merge's base for each vault.
		const items = picked.map((p) => ({ vault: p.vault, session: p.session }));
		const plan = planVaultMove(items, target, folderId, copy);
		if (!plan.moved) {
			if (plan.taken) throw new EditError('web.vault_move_taken');
			dialog = null;
			return;
		}
		/** Whether every record in `ids` is there (true), none is (false), or it can't be told (null). */
		const holds = async (vault: VaultView, ids: string[]): Promise<boolean | null> => {
			try {
				const now = await readRecords(me, vault);
				const there = ids.filter((id) => now.get(id)?.data != null).length;
				return there === ids.length ? true : there === 0 ? false : null;
			} catch {
				return null;
			}
		};
		// A lost reply leaves no acknowledged bundle to display. Refresh
		// once at the end if a separate read confirmed any such write.
		let recovered = false;
		try {
			await change(target, plan.target);
		} catch (e) {
			// Refused (another device wrote the same record, no rights, a
			// new key, too big...): nothing was written, nothing moves.
			if (!unclearWrite(e)) throw e;
			// No clear answer: the write may have gone through with its
			// reply lost. Go on only if the target holds exactly what this
			// move wrote.
			let written: boolean | null = null;
			try {
				written = vaultMoveWritten(plan, await readRecords(me, target));
			} catch {
				written = null;
			}
			if (written === false) throw e;
			if (written === null) {
				await reload();
				throw new EditError('web.vault_move_check');
			}
			recovered = true;
		}
		let failure: unknown = null;
		let unsure = false;
		let moved = 0;
		const undo = new Set<string>();
		for (const [id, removals] of plan.sources) {
			const group = plan.groups.get(id);
			if (!group) continue;
			if (failure || unsure) {
				// Not reached: these sessions stay where they were.
				undo.add(id);
				continue;
			}
			const source = items.find((i) => i.vault.id === id)?.vault;
			try {
				if (!source) throw new EditError('web.edit_failed');
				await change(source, removals);
				moved += group.sessions.length;
			} catch (e) {
				if (!source || !unclearWrite(e)) {
					// Refused: the sessions stay there, their copies go.
					failure = e;
					undo.add(id);
				} else if ((await holds(source, removals.map((r) => r.id))) === false) {
					recovered = true;
					moved += group.sessions.length; // gone: the reply was lost
				} else {
					// Still there, or can't tell: the write may yet land
					// (a slow server), so the copies stay too.
					unsure = true;
				}
			}
		}
		if (undo.size) {
			try {
				// Only what is still as this move wrote it goes; a record
				// another device changed or links to stays (and is reported).
				// Worked out on the very copy the guarded write goes onto.
				let kept = 0;
				await change({ ...target, records: vaultMoveWrites(plan) }, [], (now) => {
					const undone = undoVaultMove(plan, undo, now);
					kept = undone.kept;
					return undone.changes;
				});
				if (kept) unsure = true;
			} catch {
				unsure = true;
			}
		}
		if (unsure || recovered) await reload();
		if (unsure) throw new EditError('web.vault_move_check');
		if (failure) throw failure;
		dialog = null;
		const parts = [t('session.vault_moved', { vault: vaultLabel(target), count: String(moved) })];
		if (plan.copied) parts.push(t('session.vault_moved_creds_copied', { count: String(plan.copied) }));
		if (plan.unlinked) parts.push(t('session.vault_moved_creds_unlinked', { count: String(plan.unlinked) }));
		if (plan.taken) parts.push(t('web.vault_move_taken'));
		tell(parts.join(' '));
	}

	/** Sessions dragged onto a folder, or between two sessions (`order`). */
	async function dropSessions(vault: VaultView, sessions: Session[], folderId: string | null, order?: string[]) {
		error = '';
		try {
			const changes = order ? orderChanges(vault.sessions, order, folderId) : moveToFolder(sessions, folderId);
			if (changes.length) await change(vault, changes);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	async function dropFolder(vault: VaultView, folder: Folder, parentId: string | null) {
		error = '';
		try {
			await change(vault, [folderMoveChange(folder, parentId)]);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	const CONNECTABLE = new Set(['ssh', 'telnet', 'vnc', 'rdp', 'proxmox', 'bmc', 's3', 'mqtt']);

	/** The person's snippets (their own vault). */
	const snippetList = $derived(vaults.find((v) => v.personal)?.snippets ?? []);

	const trashCount = $derived(vaults.reduce((sum, v) => sum + (v.trash?.length ?? 0), 0));
	const openIds = $derived(new Set(tabs.map((tab) => tab.session)));
	const currentId = $derived(tabs.find((tab) => tab.key === active)?.session ?? null);
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && dialog && (dialog = null)} />

<main class:full={stage === 'open'}>
	<header>
		<img src={icon} alt="" width="28" height="28" />
		<h1>Reacher CM</h1>
		<span class="beta">{t('web.beta')}</span>
		<span class="spacer"></span>
		{#if install.available}
			<button class="install" onclick={onInstall} title={t('web.install_title')} aria-label={t('web.install')}>
				<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12M7 10l5 5 5-5M5 21h14" /></svg>
				<span>{t('web.install')}</span>
			</button>
		{/if}
		{#if stage === 'open'}
			<button onclick={reload} disabled={busy}>{t('web.refresh')}</button>
			<button onclick={() => (dialog = { kind: 'prefs' })}>{t('web.prefs_title')}</button>
			<!-- Closes the vaults and sessions; the browser stays approved, so
			     the master password opens them again. -->
			<button onclick={lock} title={t('web.sign_out_title')}>{t('web.sign_out')}</button>
		{:else if stage === 'approve' || stage === 'locked'}
			<button onclick={forgetBrowser} title={t('web.forget_browser_title')}>{t('web.forget_browser')}</button>
		{/if}
	</header>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if notice}
		<p class="notice" role="status">{notice}</p>
	{/if}

	{#if stage === 'signed-out'}
		<section class="card">
			<h2>{t('web.sign_in_title')}</h2>
			<p>{t('web.sign_in_body')}</p>
			<button class="primary" onclick={onSignIn} disabled={busy}>{t('web.sign_in')}</button>
		</section>
	{:else if stage === 'approve'}
		<section class="card">
			<h2>{t('sync_account.link_title')}</h2>
			<p>{t('web.approval_body')}</p>
			{#if !requested}
				<button class="primary" onclick={requestAccess} disabled={busy}>{t('sync_account.link_start')}</button>
			{:else if code}
				<p>{t('sync_account.link_compare')}</p>
				<p class="code" aria-live="polite">{code.slice(0, 3)} {code.slice(3)}</p>
				<p class="muted">{t('web.approval_waiting_approve')}</p>
				<button onclick={cancelRequest}>{t('web.cancel')}</button>
			{:else}
				<p class="muted">{t('sync_account.link_waiting_approver')}</p>
				<button onclick={cancelRequest}>{t('web.cancel')}</button>
			{/if}
		</section>
	{:else if stage === 'locked'}
		<form class="card" onsubmit={onUnlock}>
			<h2>{t('web.unlock_title')}</h2>
			<p>{t('web.unlock_body')}</p>
			<input
				type="password"
				autocomplete="off"
				data-1p-ignore
				placeholder={t('web.master_password')}
				aria-label={t('web.master_password')}
				bind:value={password}
				disabled={busy}
			/>
			<div class="row">
				<button class="primary" type="submit" disabled={busy || !password}>
					{busy ? t('web.unlocking') : t('web.unlock')}
				</button>
				<button type="button" class="link" onclick={forgetBrowser} disabled={busy}>{t('web.forget_browser')}</button>
			</div>
		</form>
	{/if}

	{#if stage === 'open'}
		<div class="workspace" class:on-tab={active !== null} class:has-tabs={tabs.length > 0}>
			{#if tabs.length > 0}
				<nav class="tabs" aria-label={t('web.tabs')}>
					<button class="tab list-tab" class:active={active === null} onclick={() => (active = null)}>{t('web.tab_sessions')}</button>
					{#each tabs as tab (tab.key)}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<span
							class="tab"
							class:active={active === tab.key}
							class:in-split={splitShown && split.contains(layout, keyOf(tab.key))}
							class:colored={!!tab.color}
							style:--tab-color={tab.color}
							draggable={wide}
							title={wide ? t('split.drag_hint') : undefined}
							ondragstart={(e) => {
								dragging = keyOf(tab.key);
								e.dataTransfer?.setData(TAB_DRAG, keyOf(tab.key));
								if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
							}}
							ondragend={() => ((dragging = null), (drop = null))}
						>
							{#if broadcastTargets().includes(keyOf(tab.key))}
								<svg class="tab-mark" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-label={t('broadcast.tab_mark')}><title>{t('broadcast.tab_mark')}</title><path d={BROADCAST_ICON} /></svg>
							{/if}
							<button class="tab-name" onclick={() => selectTab(tab.key)}>{tab.title}</button>
							<button class="tab-close" onclick={() => closeTab(tab.key)} title={t('web.close_tab')} aria-label={t('web.close_tab')}>×</button>
						</span>
					{/each}
				</nav>
			{/if}
			<aside class="sidebar">
				<div class="side-bar">
					<div class="list-tabs" role="tablist">
						<button role="tab" aria-selected={listTab === 'sessions'} class:on={listTab === 'sessions'} onclick={() => (listTab = 'sessions')}>{t('web.tab_sessions')}</button>
						<button role="tab" aria-selected={listTab === 'credentials'} class:on={listTab === 'credentials'} onclick={() => (listTab = 'credentials')}>{t('web.list_tab_credentials')}</button>
						{#if clusters.length}
							<button role="tab" aria-selected={listTab === 'k8s'} class:on={listTab === 'k8s'} onclick={() => (listTab = 'k8s')}>{t('nav.kubernetes')}</button>
						{/if}
					</div>
					{#if vaults.some((v) => v.personal && !v.error)}
						<button class="icon" title={t('web.vault_keys')} aria-label={t('web.vault_keys')} onclick={() => openVaultPage('keys')}>
							<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="7.5" cy="15.5" r="4.5" /><path d="M10.7 12.3 21 2M16 7l3 3M18 5l2 2" /></svg>
						</button>
					{/if}
					<button class="icon" title={t('web.vault_trash')} aria-label={t('web.vault_trash')} onclick={() => openVaultPage('trash', vaults.find((v) => v.trash?.length && !v.error))}>
						<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14" /></svg>
						{#if trashCount}<span class="count">{trashCount}</span>{/if}
					</button>
				</div>
				{#if listTab === 'k8s'}
					<ClusterList {clusters} bind:search open={openIds} current={currentId} onopen={openCluster} />
				{:else if listTab === 'credentials'}
					<CredentialList
						{vaults}
						bind:search
						onopen={(vault, id, folderId) => openVaultPage('credentials', vault, id, folderId)}
						onfolder={(vault, folder, parentId) => (dialog = { kind: 'cred-folder', vault, folder, parentId })}
						onwrite={change}
					/>
				{:else}
					<SessionTree
						{vaults}
						bind:search
						connectable={CONNECTABLE}
						open={openIds}
						current={currentId}
						onopen={openTab}
						{onaction}
						{onbulk}
						ondropsessions={dropSessions}
						ondropfolder={dropFolder}
						onorder={saveOrder}
						oncompare={(picked) => (dialog = { kind: 'compare', picked })}
						onopenall={askOpenAll}
						onrun={askRun}
						onquick={() => (dialog = { kind: 'quick' })}
					/>
				{/if}
				<p class="muted note">{t('web.read_only_note')}</p>
			</aside>
			<section class="work">
				<BroadcastBar active={active !== null ? keyOf(active) : null} />
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div class="area" class:split={splitShown} bind:this={area} ondragover={onDragOver} ondragleave={(e) => e.target === area && (drop = null)} ondrop={onDrop}>
					{#each tabs as tab (tab.key)}
						{@const rect = geo.panes.find((p) => p.id === keyOf(tab.key))}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="pane"
							class:placed={!!rect}
							class:focused={!!rect && active === tab.key}
							hidden={!rect && active !== tab.key}
							style={rect ? split.paneStyle(rect) : undefined}
							onpointerdowncapture={() => rect && (active = tab.key)}
							onfocusincapture={() => rect && (active = tab.key)}
						>
							{#each tab.pending ? [tab.current, tab.pending] : [tab.current] as attempt (attempt)}
								{@const retained = !!tab.pending && attempt !== tab.pending}
								<div hidden={retained} style:height="100%">
									<SessionView
										retry={attempt}
										reconnectError={tab.reconnectError}
										onready={() => {
											if (attempt && tab.pending === attempt) {
												tab.current = attempt;
												tab.pending = undefined;
											}
										}}
										onfailed={(reason) => {
											if (attempt && tab.pending === attempt) {
												tab.pending = undefined;
												tab.reconnectError = reason;
											}
										}}
										onreconnect={(id, name) => {
											tab.reconnectError = '';
											tab.pending = { id, name };
										}}
										found={tab.found}
										{lookup}
										active={active === tab.key && !retained}
										focusRequest={focusAsk.key === tab.key ? focusAsk.n : 0}
										snippets={snippetList}
										tabId={keyOf(tab.key)}
										consoleOf={tab.consoleOf}
										afterLogin={tab.afterLogin}
										split={wide
											? {
													can: !!splitPartner(tab.key),
													inSplit: !!rect,
													onsplit: (dir) => splitTab(tab.key, dir),
													onremove: () => leaveSplit(tab.key),
													onunsplit: () => (layout = null)
												}
											: undefined}
										onclose={() => closeTab(tab.key)}
									/>
								</div>
							{/each}
						</div>
					{/each}
					{#each geo.dividers as d (d.path)}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div class="divider {d.dir}" style={split.dividerStyle(d)} title={t('split.divider')} onpointerdown={(e) => dragDivider(e, d)}></div>
					{/each}
					{#if drop}
						<div class="drop" style="left:{drop.preview.x * 100}%;top:{drop.preview.y * 100}%;width:{drop.preview.w * 100}%;height:{drop.preview.h * 100}%">
							<span>{t(DROP_LABEL[drop.zone])}</span>
						</div>
					{/if}
					{#if active === null}
						<div class="muted empty">
							<p>{t('web.list_pick')}</p>
							<button onclick={() => (dialog = { kind: 'quick' })}>{t('session.quick_connect')}…</button>
						</div>
					{/if}
				</div>
			</section>
		</div>
		{#if dialog}
			<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
			<div class="overlay" onclick={(e) => e.target === e.currentTarget && (dialog = null)}>
				<div class="dialog" class:wide={dialog.kind === 'compare' || dialog.kind === 'run'} role="dialog" aria-modal="true">
					{#if dialog.kind === 'session'}
						{@const d = dialog}
						<SessionEditor
							vault={d.vault}
							session={d.session}
							folderId={d.folderId}
							duplicate={d.duplicate}
							personalVault={vaults.find((v) => v.personal && !v.error)}
							onsave={(raw, recordId, mine) => saveSession(d.vault, raw, recordId, mine)}
							onclearhistory={d.session && !d.duplicate ? () => clearSessionHistory(d.vault, d.session!) : undefined}
							oncancel={() => (dialog = null)}
						/>
					{:else if dialog.kind === 'folder'}
						{@const d = dialog}
						<FolderEditor
							vault={d.vault}
							folder={d.folder}
							parentId={d.parentId}
							personalVault={vaults.find((v) => v.personal && !v.error)}
							onsave={(fields, mine) => saveFolder(d.vault, d.folder, fields, mine)}
							oncancel={() => (dialog = null)}
						/>
					{:else if dialog.kind === 'vault'}
						{@const d = dialog}
						{@const vault = vaults.find((v) => v.id === d.vaultId)}
						{#if vault}
							{#key d.vaultId + (d.edit ?? '')}
								<VaultPanel
									{vault}
									{vaults}
									bind:tab={d.tab}
									edit={d.edit}
									folderId={d.folderId}
									onvault={(id) => (dialog = { kind: 'vault', vaultId: id, tab: d.tab })}
									onwrite={(changes, base) => change(base, changes)}
									onclose={() => (dialog = null)}
								/>
							{/key}
						{/if}
					{:else if dialog.kind === 'bulk'}
						{@const d = dialog}
						<BulkEditor picked={d.picked} onsave={(patch) => saveBulk(d.picked, patch)} oncancel={() => (dialog = null)} />
					{:else if dialog.kind === 'cred-folder'}
						{@const d = dialog}
						<CredentialFolderEditor
							vault={d.vault}
							folder={d.folder}
							parentId={d.parentId}
							onsave={(fields) => saveCredentialFolder(d.vault, d.folder, fields)}
							oncancel={() => (dialog = null)}
						/>
					{:else if dialog.kind === 'vault-move'}
						{@const d = dialog}
						<MoveToVault picked={d.picked} {vaults} onsave={(target, folderId, copy) => moveToVault(d.picked, target, folderId, copy)} oncancel={() => (dialog = null)} />
					{:else if dialog.kind === 'unlock-keys'}
						<UnlockKeys
							keys={dialog.keys}
							ondone={(count) => {
								dialog = null;
								if (count) tell(t('web.keys_unlocked', { count: String(count) }));
							}}
						/>
					{:else if dialog.kind === 'compare'}
						{@const d = dialog}
						<SessionCompare
							picked={d.picked}
							{vaults}
							onedit={(p) => (dialog = { kind: 'session', vault: p.vault, session: p.session, folderId: p.session.folderId, duplicate: false })}
							onclose={() => (dialog = null)}
						/>
					{:else if dialog.kind === 'run'}
						{@const d = dialog}
						<RunCommand picked={d.picked} tag={d.tag} {foundOf} {lookupFrom} onclose={() => (dialog = null)} />
					{:else if dialog.kind === 'quick'}
						<QuickConnect onconnect={openQuick} oncancel={() => (dialog = null)} />
					{:else if dialog.kind === 'open-all'}
						{@const d = dialog}
						{@const count = String(d.picked.length)}
						{@const terminals = d.picked.filter((p) => p.session.kind === 'ssh' || p.session.kind === 'telnet').length}
						<div class="editor card">
							<h2>{'tag' in d.from ? t('tags.open_title', { count, tag: d.from.tag }) : t('folder.open_all_title', { count })}</h2>
							<p>{'tag' in d.from ? t('tags.open_message', { tag: d.from.tag }) : t('folder.open_all_message', { name: d.from.folder })}</p>
							{#if terminals > 1}
								<label class="check"><input type="checkbox" bind:checked={d.broadcast} /> {t('tags.open_broadcast', { count: String(terminals) })}</label>
								{#if d.broadcast && broadcastTargets().length}<p class="muted note-small">{t('web.broadcast_replaces')}</p>{/if}
							{/if}
							<div class="row">
								<button class="primary" onclick={() => openAll(d.picked, d.broadcast)}>{t('folder.open_all_confirm', { count })}</button>
								<button onclick={() => (dialog = null)}>{t('web.cancel')}</button>
							</div>
						</div>
					{:else}
						<PrefsPanel onclose={() => (dialog = null)} ontags={() => openVaultPage('tags')} />
					{/if}
				</div>
			</div>
		{/if}
	{:else if stage === 'loading'}
		<p class="muted">{t('web.loading')}</p>
	{/if}
	<Toasts />
</main>

<style>
	main {
		max-width: 520px;
		margin: 0 auto;
		padding: max(16px, var(--safe-top)) max(16px, var(--safe-right)) max(16px, var(--safe-bottom)) max(16px, var(--safe-left));
	}
	/* The open app fills the screen; on touch screens the part above an
	   on-screen keyboard (lib/viewport.ts), so the terminal and its key row
	   stay in view. Safe areas keep it clear of notches and the home bar. */
	main.full {
		max-width: none;
		position: fixed;
		left: 0;
		right: 0;
		top: var(--vv-top, 0px);
		height: var(--vv-height, 100dvh);
		display: flex;
		flex-direction: column;
		padding: max(10px, var(--safe-top)) max(12px, var(--safe-right)) max(12px, var(--safe-bottom)) max(12px, var(--safe-left));
	}
	.install {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		margin-bottom: 20px;
	}
	main.full header {
		flex-wrap: wrap;
		gap: 6px;
		padding-bottom: 8px;
		margin-bottom: 0;
		border-bottom: 1px solid var(--border);
	}
	main.full header button {
		background: transparent;
		border-color: transparent;
		font-size: 13px;
		font-weight: 500;
	}
	main.full header button:enabled:hover,
	.side-bar .icon:hover {
		background: var(--color-surface-hover);
	}
	h1 {
		font-size: 18px;
		margin: 0;
	}
	h2 {
		font-size: 16px;
		margin: 0 0 8px;
	}
	.beta {
		font-size: 11px;
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 1px 8px;
		color: var(--text-2);
	}
	.spacer {
		flex: 1;
	}
	.card {
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 20px;
		display: flex;
		flex-direction: column;
		gap: 12px;
		align-items: flex-start;
	}
	.card p {
		margin: 0;
		line-height: 1.5;
	}
	.row {
		display: flex;
		gap: 10px;
		align-items: center;
	}
	.link {
		background: none;
		border: none;
		color: var(--text-2);
		text-decoration: underline;
	}
	.code {
		font-size: 32px;
		font-family: ui-monospace, monospace;
		letter-spacing: 4px;
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
	}
	.notice {
		margin: 0 0 8px;
		font-size: 13px;
		color: var(--text-2);
	}
	/* Desktop-like: the session list on the left, tabs and the session on
	   the right. On a phone one at a time, the tab bar switching. */
	.workspace {
		flex: 1;
		min-height: 0;
		display: grid;
		grid-template-columns: 300px minmax(0, 1fr);
		grid-template-rows: auto minmax(0, 1fr);
		grid-template-areas: 'side tabs' 'side work';
	}
	.sidebar {
		grid-area: side;
		display: flex;
		flex-direction: column;
		min-height: 0;
		border-right: 1px solid var(--border);
		background: var(--bg-2);
		padding: 8px;
		min-width: 0;
	}
	.side-bar {
		display: flex;
		align-items: center;
		gap: 4px;
		margin-bottom: 8px;
	}
	.list-tabs {
		display: flex;
		flex: 1;
		gap: 2px;
		min-width: 0;
		overflow-x: auto;
		background: var(--bg-3);
		border-radius: 8px;
		padding: 2px;
	}
	.list-tabs button {
		flex: 1;
		border: none;
		background: none;
		border-radius: 6px;
		padding: 4px 8px;
		font-size: 13px;
		color: var(--text-2);
	}
	.list-tabs button.on {
		background: var(--bg);
		font-weight: 500;
		color: inherit;
		box-shadow: 0 1px 2px rgba(0, 0, 0, 0.15);
	}
	.side-bar .icon {
		position: relative;
		border: none;
		background: none;
		padding: 5px 6px;
		color: var(--text-2);
		display: inline-flex;
		align-items: center;
		gap: 3px;
		font-size: 11px;
	}
	.side-bar .icon:hover {
		color: inherit;
	}
	.note {
		font-size: 12px;
		margin: 8px 4px 0;
		line-height: 1.4;
	}
	.work {
		grid-area: work;
		padding: 8px 0 0 8px;
		min-height: 0;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.area {
		position: relative;
		flex: 1;
		min-height: 0;
	}
	.pane {
		height: 100%;
	}
	.pane.placed {
		position: absolute;
		padding: 4px;
		border: 1px solid transparent;
		border-radius: 8px;
		overflow: hidden;
	}
	.pane.focused {
		border-color: var(--accent);
	}
	.divider {
		position: absolute;
		z-index: 5;
		touch-action: none;
	}
	.divider.row {
		cursor: col-resize;
	}
	.divider.column {
		cursor: row-resize;
	}
	.divider:hover {
		background: color-mix(in srgb, var(--accent) 50%, transparent);
	}
	.drop {
		position: absolute;
		z-index: 6;
		pointer-events: none;
		background: color-mix(in srgb, var(--accent) 22%, transparent);
		border: 2px solid var(--accent);
		border-radius: 8px;
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.drop span {
		background: var(--bg-2);
		padding: 4px 10px;
		border-radius: 6px;
	}
	.tab-mark {
		margin-left: 8px;
		color: var(--color-warning);
	}
	.empty {
		margin-top: 40px;
		text-align: center;
	}
	.empty button {
		width: auto;
	}
	.tabs .list-tab {
		display: none;
	}
	@media (max-width: 760px) {
		.workspace {
			grid-template-columns: minmax(0, 1fr);
			grid-template-areas: 'tabs' 'side';
		}
		.workspace.on-tab {
			grid-template-areas: 'tabs' 'work';
		}
		.workspace.on-tab .sidebar,
		.workspace:not(.on-tab) .work {
			display: none;
		}
		.sidebar {
			border-right: none;
		}
		.work {
			padding-left: 0;
		}
		.tabs .list-tab {
			display: inline-flex;
		}
		main.full header h1,
		main.full .beta {
			display: none;
		}
		main.full header button {
			padding: 5px 10px;
			white-space: nowrap;
		}
		main.full .install span {
			display: none;
		}
	}
	.tabs {
		grid-area: tabs;
		display: flex;
		overflow-x: auto;
		background: var(--bg-2);
		border-bottom: 1px solid var(--border);
	}
	.tab {
		display: inline-flex;
		align-items: center;
		min-height: 36px;
		flex: 0 0 auto;
		border: none;
		border-right: 1px solid var(--border);
		background: transparent;
		color: var(--text-2);
		white-space: nowrap;
	}
	.tab,
	.tab button {
		border-radius: 0;
		font-size: 13px;
	}
	.tab button {
		align-self: stretch;
		border: none;
		background: transparent;
		color: inherit;
		font-weight: inherit;
	}
	.tab:hover,
	.tab .tab-close:hover {
		background: var(--color-surface-hover);
		color: var(--text);
	}
	.tab.active {
		background: var(--bg);
		color: var(--text);
		font-weight: 500;
		box-shadow: inset 0 2px var(--accent);
	}
	.tab.colored {
		box-shadow: inset 0 3px var(--tab-color);
	}
	.tab-name {
		max-width: min(220px, 60vw);
		padding: 6px 4px 6px 12px;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.tab .tab-close {
		min-width: 32px;
		padding: 4px;
		font-size: 16px;
		color: var(--text-2);
	}
	@media (pointer: coarse) {
		main.full header button,
		.side-bar button,
		.tab {
			min-height: 44px;
		}
		.side-bar .icon,
		.tab .tab-close {
			min-width: 44px;
			justify-content: center;
		}
	}
	.overlay {
		position: fixed;
		inset: 0;
		z-index: 30;
		background: rgba(0, 0, 0, 0.45);
		display: flex;
		align-items: flex-start;
		justify-content: center;
		padding: calc(6vh + var(--safe-top)) max(12px, var(--safe-right)) calc(12px + var(--safe-bottom)) max(12px, var(--safe-left));
		overflow-y: auto;
		overscroll-behavior: contain;
	}
	.dialog {
		width: min(640px, 100%);
	}
	.dialog.wide {
		width: min(1100px, 100%);
	}
	.dialog h2,
	.dialog p {
		margin: 0;
	}
	.dialog .row {
		display: flex;
		gap: 8px;
	}
	.dialog label.check {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 13px;
	}
	.dialog label.check input {
		width: auto;
	}
	.note-small {
		font-size: 12px;
	}
	.pane[hidden] {
		display: none;
	}
</style>
