<!--
	A session's settings, new or saved, with the app's own labels: name,
	type, address, login (its own, a saved credential, its folder's or each
	person's own), route, folder, tags, tab colour, notes, and the options
	of its type (terminal, Telnet, RDP, VNC). Whatever else a saved session
	has is kept as it is; the app edits it.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError, newId, withPassword, type MyLogin } from './lib/edit';
	import { agents as listAgents, SshError, type Agent } from './lib/ssh';
	import { server } from './lib/auth';
	import { prefs } from './lib/prefs.svelte';
	import { monitoringWanted } from './lib/monitoring';
	import TermThemeSelect from './TermThemeSelect.svelte';
	import type { Folder, Session, VaultView } from './lib/vault';
	import { inheritedTabColor, type TabColorFolder } from '#lib/sessions/tab-colors.js';
	import { RDP_KEYBOARDS, RDP_RESOLUTIONS } from '#lib/sessions/rdp-lists.js';
	import { savedResolution } from './lib/rdp-size';
	import TabColors from './TabColors.svelte';
	import PasswordHistory, { type PastPassword } from './PasswordHistory.svelte';

	interface Props {
		vault: VaultView;
		/** The saved session, or null for a new one. */
		session: Session | null;
		/** A new session's folder. */
		folderId?: string | null;
		/** Copy of `session` as a new one. */
		duplicate?: boolean;
		/** The account's own vault: the reader's own logins. */
		personalVault?: VaultView;
		/** `myLogin` is set when the reader's own login changed. */
		onsave: (raw: Record<string, any>, recordId: string, myLogin?: MyLogin) => Promise<void>;
		/** Forget the saved session's previous passwords (Clear history). */
		onclearhistory?: () => Promise<void>;
		oncancel: () => void;
	}
	let { vault, session, folderId = null, duplicate = false, personalVault, onsave, onclearhistory, oncancel }: Props = $props();

	const KINDS = ['ssh', 'telnet', 'rdp', 'vnc'];
	const PORTS: Record<string, number> = { ssh: 22, telnet: 23, rdp: 3389, vnc: 5900 };

	// svelte-ignore state_referenced_locally
	const raw: Record<string, any> = session ? structuredClone($state.snapshot(session.raw)) : {};
	const auth: Record<string, any> = raw.auth_method ?? { type: 'Password' };
	// svelte-ignore state_referenced_locally
	const credentialChoices = [...vault.credentials.values()]
		.filter((c) => typeof c.id === 'string')
		.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }));
	/** '' the folder's saved credential if one applies, else its own;
	 *  'own' its own even then; 'personal' each person's own; or a saved
	 *  credential's id. */
	let credentialId = $state<string>(typeof raw.credential_id === 'string' ? raw.credential_id : '');
	const OWN = 'own';
	const PERSONAL = 'personal';
	const DEFAULT_KEY = '@default';

	// svelte-ignore state_referenced_locally
	let name = $state(duplicate ? t('session.clone_name', { name: raw.name ?? '' }) : (raw.name ?? ''));
	let kind = $state<string>(raw.kind ?? 'ssh');
	/** An SSH session that opens the file manager alone (the app's Transfers
	 *  tab): 'sftp', 'scp', or '' for a terminal. */
	const savedFiles: string = (raw.kind ?? 'ssh') === 'ssh' && (raw.files === 'sftp' || raw.files === 'scp') ? raw.files : '';
	let files = $state<string>(savedFiles);
	/** The kind picked in the list: a kind, or a files protocol. */
	let choice = $state<string>(savedFiles || (raw.kind ?? 'ssh'));
	/** The list, grouped as the app's editor tabs. SCP is kept for a
	 *  session saved with it (the web app opens it over SFTP). */
	const KIND_GROUPS: [string, string[]][] = [
		['session.category_terminal', ['ssh', 'telnet']],
		['session.category_desktop', ['rdp', 'vnc']],
		['session.category_transfer', savedFiles === 'scp' ? ['sftp', 'scp'] : ['sftp']]
	];
	let host = $state<string>(raw.host ?? '');
	let port = $state<string>(raw.port ? String(raw.port) : '');
	let username = $state<string>(raw.username ?? '');
	let password = $state('');
	/** How the session's own login signs in: '' a password, an imported
	 *  key's id, '@default' (My default key) or '@kept' (a key the browser
	 *  can't pick: a file, or one kept in the session). */
	let signIn = $state<string>(auth.type === 'Key' ? (auth.key_id || '@kept') : auth.type === 'Password' ? '' : '@kept');
	// svelte-ignore state_referenced_locally
	const keys = vault.personal ? (vault.sshKeys ?? []) : [];
	let domain = $state<string>(raw.domain ?? '');
	// svelte-ignore state_referenced_locally
	let folder = $state<string>(session ? (session.folderId ?? '') : (folderId ?? ''));
	let tags = $state<string>(Array.isArray(raw.tags) ? raw.tags.join(', ') : '');
	let notes = $state<string>(raw.notes ?? '');
	let favorite = $state<boolean>(raw.favorite === true);
	/** "Connect through": the steps as saved; the page adds Link agents and
	 *  saved SSH sessions, and keeps the rest (proxies, WireGuard, typed-in
	 *  SSH servers) as they are. */
	let route = $state<Record<string, any>[]>(Array.isArray(raw.route) ? structuredClone(raw.route) : []);
	let agentList = $state<Agent[] | null>(null);
	let agentError = $state('');
	let adding = $state<'' | 'link' | 'ssh' | 'proxy'>('');
	/** A proxy step being typed in. */
	let proxyForm = $state({ type: 'socks5', host: '', port: 1080, username: '', password: '' });
	const PROXY_TYPES: [string, string][] = [
		['socks5', 'SOCKS5'],
		['socks4', 'SOCKS4'],
		['http', 'HTTP']
	];
	let busy = $state(false);
	let error = $state('');

	const otherKind = !KINDS.includes(raw.kind ?? 'ssh');
	/** The passwords it had before (a saved session's own). */
	// svelte-ignore state_referenced_locally
	let history = $state<PastPassword[]>(session && !duplicate && Array.isArray(raw.password_history) ? raw.password_history : []);
	async function clearHistory() {
		error = '';
		try {
			await onclearhistory?.();
			delete raw.password_history;
			history = [];
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
			throw e;
		}
	}
	const hasPassword = auth.type === 'Password' && !!auth.password;

	/** The credential the nearest folder names, for the folder picked here. */
	const folderCredential = $derived.by(() => {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const seen = new Set<string>();
		let id: string | null = folder || null;
		while (id && !seen.has(id)) {
			seen.add(id);
			const f = byId.get(id);
			if (!f) return null;
			const linked = f.raw?.credential_id;
			if (typeof linked === 'string' && linked) return { folder: f, id: linked, credential: vault.credentials.get(linked) ?? null };
			id = f.parent_id;
		}
		return null;
	});
	const personalFromFolder = $derived(credentialId === '' && folderCredential?.id === PERSONAL);
	const personal = $derived(credentialId === PERSONAL || personalFromFolder);
	/** The saved credential the login comes from; null: the fields below. */
	const usedCredential = $derived(
		credentialId === OWN || personal ? null : credentialId ? (vault.credentials.get(credentialId) ?? null) : (folderCredential?.credential ?? null)
	);
	const missingCredential = $derived(!!credentialId && credentialId !== OWN && credentialId !== PERSONAL && !vault.credentials.has(credentialId));
	/** The session's own fields sign in. */
	const ownLogin = $derived(!personal && !usedCredential && !missingCredential && !(credentialId === '' && folderCredential));

	// svelte-ignore state_referenced_locally
	const sessionId: string = session && !duplicate ? String(raw.id ?? '') : newId();
	/** Where the reader's own choice is filed: the folder that asks, else the session. */
	const myTarget = $derived(personalFromFolder && folderCredential ? folderCredential.folder.id : sessionId);
	// svelte-ignore state_referenced_locally
	const myCredentials = [...(personalVault?.credentials.values() ?? [])]
		.filter((c) => typeof c.id === 'string' && !c.vault_id)
		.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }));
	// svelte-ignore state_referenced_locally
	const myChoices = personalVault?.loginChoices ?? new Map<string, string>();
	let myLogin = $state<Record<string, string>>({});
	const myChoice = $derived(myTarget in myLogin ? myLogin[myTarget] : (myChoices.get(myTarget) ?? ''));
	function pickMine(id: string) {
		myLogin = { ...myLogin, [myTarget]: id };
	}

	/** Tab colour: a colour name, 'none', or null to follow the folder. */
	let tabColor = $state<string | null>(typeof raw.tab_color === 'string' ? raw.tab_color : null);
	const inheritedColor = $derived.by(() => {
		const map = new Map<string, TabColorFolder>(
			vault.folders.map((f) => [f.id, { id: f.id, parent_id: f.parent_id, tab_color: f.raw?.tab_color ?? null, color: f.color ?? null }])
		);
		const source = prefs.tabColors === 'off' ? 'set' : prefs.tabColors;
		return inheritedTabColor(folder || null, map, source)?.css ?? null;
	});

	/** Terminal (SSH, Telnet): '' is the app's default. */
	const TERMINAL_TYPES = ['xterm-256color', 'xterm', 'vt100', 'vt220', 'linux', 'screen-256color', 'tmux-256color', 'ansi', 'dumb'];
	const terminal: Record<string, any> = raw.terminal && typeof raw.terminal === 'object' ? raw.terminal : {};
	const monitoringDefault = $derived(monitoringWanted(String(raw.detected_os ?? '').toLowerCase(), null, prefs.serverMonitoring));
	let monitoring = $state<boolean | null>(typeof raw.monitoring === 'boolean' ? raw.monitoring : null);
	let termType = $state<string>(typeof terminal.term === 'string' ? terminal.term : '');
	let backspace = $state<string>(terminal.backspace === 'ctrlh' ? 'ctrlh' : '');
	let cursorStyle = $state<string>(['block', 'underline', 'bar'].includes(raw.cursor_style) ? raw.cursor_style : '');
	let cursorBlink = $state<string>(raw.cursor_blink === true ? 'on' : raw.cursor_blink === false ? 'off' : '');
	let terminalTheme = $state<string>(typeof raw.terminal_theme === 'string' ? raw.terminal_theme : '');

	/** Telnet. */
	const telnetRaw: Record<string, any> = raw.telnet && typeof raw.telnet === 'object' ? raw.telnet : {};
	let telnetMode = $state<string>(['active', 'passive', 'raw'].includes(telnetRaw.mode) ? telnetRaw.mode : 'active');
	let telnetNewline = $state<string>(['crlf', 'cr', 'lf'].includes(telnetRaw.newline) ? telnetRaw.newline : 'crlf');
	let telnetBackspace = $state<string>(telnetRaw.backspace === 'ctrlh' ? 'ctrlh' : 'del');

	/** RDP: '' is the default. */
	const rdpRaw: Record<string, any> = raw.rdp && typeof raw.rdp === 'object' ? raw.rdp : {};
	let rdpClipboard = $state<string>(typeof raw.rdp_clipboard === 'string' ? raw.rdp_clipboard : '');
	let rdpResolution = $state<string>(typeof rdpRaw.resolution === 'string' ? rdpRaw.resolution : '');
	let rdpColors = $state<string>(rdpRaw.color_depth ? String(rdpRaw.color_depth) : '');
	let rdpKeyboard = $state<string>(rdpRaw.keyboard_layout ? Number(rdpRaw.keyboard_layout).toString(16).toUpperCase().padStart(4, '0') : '');
	let rdpPerformance = $state<string>(typeof rdpRaw.performance === 'string' ? rdpRaw.performance : '');
	let rdpSound = $state<string>(rdpRaw.sound === 'off' ? 'off' : '');
	let rdpAdmin = $state<boolean>(rdpRaw.admin === true);
	let rdpProgram = $state<string>(typeof rdpRaw.program === 'string' ? rdpRaw.program : '');
	let rdpWorkDir = $state<string>(typeof rdpRaw.work_dir === 'string' ? rdpRaw.work_dir : '');
	const rdpRemoteApp = rdpRaw.remote_app === true;
	const resolutionChoices = $derived(rdpResolution && !RDP_RESOLUTIONS.includes(rdpResolution) ? [rdpResolution, ...RDP_RESOLUTIONS] : RDP_RESOLUTIONS);
	const keyboardChoices = $derived(rdpKeyboard && !RDP_KEYBOARDS.some(([id]) => id === rdpKeyboard) ? [...RDP_KEYBOARDS, [rdpKeyboard, rdpKeyboard] as [string, string]] : RDP_KEYBOARDS);

	/** The type whose options show. */
	const shownKind = $derived(otherKind ? String(raw.kind) : kind);

	/** VNC. */
	const vncRaw: Record<string, any> = raw.vnc && typeof raw.vnc === 'object' ? raw.vnc : {};
	let vncEncryption = $state<string>(['vencrypt', 'tls'].includes(vncRaw.encryption) ? vncRaw.encryption : '');

	/** Folders as "Parent / Child", sorted. */
	const folderChoices = $derived.by(() => {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const path = (f: Folder) => {
			const names: string[] = [];
			const seen = new Set<string>();
			let current: Folder | undefined = f;
			while (current && !seen.has(current.id)) {
				seen.add(current.id);
				names.unshift(current.name);
				current = current.parent_id ? byId.get(current.parent_id) : undefined;
			}
			return names.join(' / ');
		};
		return vault.folders.map((f) => ({ id: f.id, path: path(f) })).sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	});

	// svelte-ignore state_referenced_locally
	let lastKind = kind;
	/** A port that was the old type's default follows the new type. */
	function kindChanged() {
		files = choice === 'sftp' || choice === 'scp' ? choice : '';
		kind = files ? 'ssh' : choice;
		if (Number(port) === PORTS[lastKind]) port = '';
		lastKind = kind;
	}

	const sshSessions = $derived(
		vault.sessions.filter((s) => s.kind === 'ssh' && s.id !== session?.id).sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }))
	);

	function stepLabel(step: Record<string, any>): string {
		switch (step?.type) {
			case 'link':
				return t('web.route_link', { name: step.name || step.agent });
			case 'ssh': {
				const s = vault.sessions.find((x) => x.id === step.session_id);
				return t('web.route_ssh', { name: s?.name ?? t('web.route_missing') });
			}
			case 'jump':
				return t('web.route_jump', { host: `${step.username ? `${step.username}@` : ''}${step.host}:${step.port ?? 22}` });
			case 'proxy':
				return t('web.route_proxy', {
					type: PROXY_TYPES.find(([v]) => v === String(step.proxy_type ?? '').toLowerCase())?.[1] ?? String(step.proxy_type ?? ''),
					host: `${step.host ?? ''}:${step.port ?? ''}`
				});
			case 'wireguard':
				return t('web.route_wireguard');
			default:
				return String(step?.type ?? '?');
		}
	}

	async function startAdd(what: 'link' | 'ssh' | 'proxy') {
		adding = what;
		if (what === 'proxy') proxyForm = { type: 'socks5', host: '', port: 1080, username: '', password: '' };
		if (what === 'link' && !agentList) {
			agentError = '';
			try {
				agentList = await listAgents();
			} catch (e) {
				agentError = e instanceof SshError ? t(e.key, e.params) : t('web.edit_failed');
				agentList = [];
			}
		}
	}

	function addLink(agent: Agent) {
		// Only first: the agent is where the route starts.
		route = [{ type: 'link', server: server(), agent: agent.id, name: agent.name }, ...route.filter((s) => s.type !== 'link' && s.type !== 'wireguard')];
		adding = '';
	}

	function addSsh(id: string) {
		if (!id) return;
		route = [...route, { type: 'ssh', session_id: id }];
		adding = '';
	}

	/** The typed-in proxy as the app saves a proxy step. */
	function addProxy() {
		const host = proxyForm.host.trim();
		const port = Number(proxyForm.port);
		if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return;
		const step: Record<string, any> = { type: 'proxy', proxy_type: proxyForm.type, host, port };
		if (proxyForm.username.trim()) step.username = proxyForm.username.trim();
		if (proxyForm.password) step.password = proxyForm.password;
		route = [...route, step];
		adding = '';
	}

	function proxyTypeChanged() {
		// The usual port of the type, unless one was typed.
		if ([1080, 3128, 8080].includes(Number(proxyForm.port))) proxyForm.port = proxyForm.type === 'http' ? 8080 : 1080;
	}

	function moveStep(i: number, by: number) {
		const j = i + by;
		if (j < 0 || j >= route.length) return;
		const next = [...route];
		[next[i], next[j]] = [next[j], next[i]];
		// A Link agent or WireGuard tunnel stays first.
		if (['link', 'wireguard'].includes(next[j]?.type) && j !== 0) return;
		if (['link', 'wireguard'].includes(next[i]?.type) && i !== 0) return;
		route = next;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (!name.trim()) {
			error = t('web.edit_name_required');
			return;
		}
		let out: Record<string, any> = { ...raw };
		const fresh = !session || duplicate;
		if (fresh) {
			out.id = sessionId;
			delete out.host_keys;
			delete out.host_keys_removed;
			delete out.password_history;
			// A clone comes after the sessions placed in its folder, as in the app.
			delete out.order;
			// A shared vault's items say which vault they are in; the personal
			// vault's do not.
			if (vault.personal) delete out.vault_id;
			else out.vault_id = vault.id;
		}
		out.name = name.trim();
		if (!otherKind) {
			if (kind === 'ssh') delete out.kind;
			else out.kind = kind;
			if (kind === 'ssh' && files) out.files = files;
			else delete out.files;
		}
		out.host = host.trim();
		const p = Number(port);
		out.port = Number.isInteger(p) && p > 0 && p < 65536 ? p : (PORTS[kind] ?? out.port ?? 22);
		out.username = username.trim();
		if (kind === 'rdp' && domain.trim()) out.domain = domain.trim();
		else delete out.domain;
		out.folder_id = folder || null;
		out.tags = [...new Set(tags.split(',').map((x) => x.trim()).filter(Boolean))];
		if (notes.trim()) out.notes = notes;
		else delete out.notes;
		if (favorite) out.favorite = true;
		else delete out.favorite;

		if (credentialId) out.credential_id = credentialId;
		else delete out.credential_id;
		if (ownLogin) {
			if (signIn === '') out = withPassword(out, password, fresh, true);
			else if (signIn !== '@kept') {
				const keep = auth.type === 'Key' && auth.key_id === signIn && auth.passphrase ? { passphrase: auth.passphrase } : {};
				out.auth_method = { type: 'Key', key_id: signIn, ...keep };
			} else if (!out.auth_method) out.auth_method = { type: 'Password' };
		}
		if (route.length) out.route = $state.snapshot(route);
		else delete out.route;
		if (!Array.isArray(out.tags)) out.tags = [];
		if (tabColor) out.tab_color = tabColor;
		else delete out.tab_color;
		const kindNow = otherKind ? String(raw.kind) : kind;
		if (kindNow === 'ssh' || kindNow === 'telnet') {
			if (kindNow === 'ssh' && !files && monitoring !== (raw.monitoring ?? null)) {
				if (monitoring === null) delete out.monitoring;
				else out.monitoring = monitoring;
			}
			const term = termType.trim();
			if (kindNow === 'ssh' && term && (term.length > 64 || !/^[\x21-\x7e]+$/.test(term))) {
				error = t('session.term_type_invalid');
				return;
			}
			const next: Record<string, any> = { ...terminal };
			if (term && term !== 'xterm-256color') next.term = term;
			else delete next.term;
			if (backspace === 'ctrlh') next.backspace = 'ctrlh';
			else delete next.backspace;
			for (const key of Object.keys(next)) if (next[key] === null || next[key] === undefined) delete next[key];
			if (kindNow === 'ssh' && Object.keys(next).length) out.terminal = next;
			else if (kindNow === 'ssh') delete out.terminal;
			if (cursorStyle) out.cursor_style = cursorStyle;
			else delete out.cursor_style;
			if (cursorBlink) out.cursor_blink = cursorBlink === 'on';
			else delete out.cursor_blink;
			if (terminalTheme) out.terminal_theme = terminalTheme;
			else delete out.terminal_theme;
		}
		if (kindNow === 'telnet') {
			const next = { ...telnetRaw, mode: telnetMode, newline: telnetNewline, backspace: telnetBackspace };
			if (next.mode === 'active' && next.newline === 'crlf' && next.backspace === 'del' && Object.keys(next).length === 3) delete out.telnet;
			else out.telnet = next;
		}
		if (kindNow === 'rdp') {
			if (rdpClipboard) out.rdp_clipboard = rdpClipboard;
			else delete out.rdp_clipboard;
			const next: Record<string, any> = { ...rdpRaw };
			const set = (key: string, value: unknown) => {
				if (value === '' || value === null || value === undefined || value === false) delete next[key];
				else next[key] = value;
			};
			set('resolution', savedResolution(rdpResolution, rdpRaw.resolution));
			set('color_depth', rdpColors ? Number(rdpColors) : null);
			set('keyboard_layout', rdpKeyboard ? parseInt(rdpKeyboard, 16) : null);
			set('performance', rdpPerformance);
			set('sound', rdpSound);
			set('admin', rdpAdmin);
			if (!rdpRemoteApp) {
				set('program', rdpProgram.trim());
				set('work_dir', rdpProgram.trim() ? rdpWorkDir.trim() : '');
			}
			for (const key of Object.keys(next)) if (next[key] === null || next[key] === undefined) delete next[key];
			if (Object.keys(next).length) out.rdp = next;
			else delete out.rdp;
		}
		if (kindNow === 'vnc') {
			const next: Record<string, any> = { ...vncRaw };
			if (vncEncryption) next.encryption = vncEncryption;
			else delete next.encryption;
			if (next.encryption || (Array.isArray(next.certs) && next.certs.length)) out.vnc = next;
			else delete out.vnc;
		}
		// The reader's own login, when they picked or changed it here.
		const mine = personal && myTarget in myLogin && myLogin[myTarget] !== (myChoices.get(myTarget) ?? '')
			? { target: myTarget, credentialId: myLogin[myTarget] || null }
			: undefined;

		busy = true;
		try {
			await onsave(out, fresh ? out.id : (session?.recordId ?? out.id), mine);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

<form class="editor card" onsubmit={save}>
	<h2>{session && !duplicate ? t('web.edit_title', { name: session.name }) : t('web.edit_title_new')}</h2>
	<p class="muted">{vault.name || t('web.vault_unnamed')}{vault.organization ? ` · ${vault.organization}` : ''}</p>
	<div class="grid">
		<label>
			<span>{t('web.edit_name')}</span>
			<input bind:value={name} required />
		</label>
		<label>
			<span>{t('web.edit_kind')}</span>
			{#if otherKind}
				<input value={t('web.edit_other_kind', { kind: String(raw.kind).toUpperCase() })} disabled />
			{:else}
				<select bind:value={choice} onchange={kindChanged}>
					{#each KIND_GROUPS as [group, list] (group)}
						<optgroup label={t(group)}>
							{#each list as k (k)}<option value={k}>{k === 'sftp' || k === 'scp' ? t(`session.protocol_${k}`) : k.toUpperCase()}</option>{/each}
						</optgroup>
					{/each}
				</select>
			{/if}
		</label>
		<label class="wide">
			<span>{t('web.edit_host')}</span>
			<input bind:value={host} autocomplete="off" spellcheck="false" />
		</label>
		<label>
			<span>{t('web.edit_port')}</span>
			<input bind:value={port} inputmode="numeric" placeholder={String(PORTS[kind] ?? '')} />
		</label>
		<label>
			<span>{personal ? t('credential.personal_username') : t('web.edit_username')}</span>
			<input bind:value={username} autocomplete="off" data-1p-ignore spellcheck="false" />
		</label>
		{#if kind === 'rdp'}
			<label>
				<span>{t('web.edit_domain')}</span>
				<input bind:value={domain} autocomplete="off" spellcheck="false" />
			</label>
		{/if}
		<label class="wide">
			<span>{t('credential.login')}</span>
			<select bind:value={credentialId}>
				{#if folderCredential}
					<option value="">
						{folderCredential.id === PERSONAL
							? t('credential.from_folder_personal', { folder: folderCredential.folder.name })
							: folderCredential.credential
								? t('credential.from_folder', { name: String(folderCredential.credential.name ?? ''), folder: folderCredential.folder.name })
								: t('credential.from_folder_missing', { folder: folderCredential.folder.name })}
					</option>
					<option value={OWN}>{t('credential.own_login')}</option>
				{:else}
					<option value="">{t('credential.own_login')}</option>
				{/if}
				{#if !vault.personal || credentialId === PERSONAL}
					<option value={PERSONAL}>{t('credential.personal_login')}</option>
				{/if}
				{#each credentialChoices as c (c.id)}<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>{/each}
				{#if missingCredential}<option value={credentialId}>{t('credential.missing')}</option>{/if}
			</select>
			{#if personal}
				<small class="hint">{t('credential.personal_hint')}</small>
			{:else if usedCredential}
				<small class="hint">{t('credential.login_hint', { username: String(usedCredential.username ?? '') })}</small>
			{:else if missingCredential}
				<small class="hint">{t('credential.missing_hint')}</small>
			{/if}
		</label>
		{#if personal}
			<label class="wide">
				<span>{t('credential.personal_pick_title')}</span>
				<select value={myChoice} onchange={(e) => pickMine(e.currentTarget.value)} disabled={!personalVault}>
					<option value="">{t('web.edit_personal_none')}</option>
					{#each myCredentials as c (c.id)}<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>{/each}
					<option value={DEFAULT_KEY}>{t('credential.personal_default_key')}</option>
					{#if myChoice && myChoice !== DEFAULT_KEY && !myCredentials.some((c) => c.id === myChoice)}
						<option value={myChoice}>{t('credential.missing')}</option>
					{/if}
				</select>
				{#if myChoice === DEFAULT_KEY}<small class="hint">{t('credential.personal_default_key_desc')}</small>{/if}
				{#if myCredentials.length === 0}<small class="hint">{t('credential.personal_pick_none')}</small>{/if}
			</label>
		{/if}
		{#if ownLogin}
			<label class="wide">
				<span>{t('web.cred_login')}</span>
				<select bind:value={signIn}>
					<option value="">{t('web.edit_password')}</option>
					{#if signIn === '@kept'}<option value="@kept">{t('web.cred_key_kept')}</option>{/if}
					{#each keys as k (k.id)}<option value={k.id}>{t('web.cred_key', { name: k.name })}</option>{/each}
					<option value="@default">{t('web.cred_default_key')}</option>
					{#if signIn && !['@kept', '@default'].includes(signIn) && !keys.some((k) => k.id === signIn)}
						<option value={signIn}>{t('web.cred_key_missing')}</option>
					{/if}
				</select>
			</label>
			{#if signIn === ''}
				<label class="wide">
					<span>{t('web.edit_password')}</span>
					<input type="password" bind:value={password} autocomplete="off" data-1p-ignore placeholder={hasPassword ? t('web.edit_password_keep') : ''} />
				</label>
				{#if onclearhistory && history.length}<div class="wide"><PasswordHistory entries={history} onuse={(p) => (password = p)} onclear={clearHistory} disabled={busy} /></div>{/if}
			{/if}
		{/if}
		<div class="wide route">
			<span class="label">{t('web.route_title')}</span>
			{#if route.length === 0}<p class="muted small">{t('web.route_direct')}</p>{/if}
			{#each route as step, i (i)}
				<div class="step">
					<span class="step-name">{i + 1}. {stepLabel(step)}</span>
					<button type="button" onclick={() => moveStep(i, -1)} disabled={i === 0} aria-label={t('web.route_up')}>↑</button>
					<button type="button" onclick={() => moveStep(i, 1)} disabled={i === route.length - 1} aria-label={t('web.route_down')}>↓</button>
					<button type="button" onclick={() => (route = route.filter((_, k) => k !== i))} aria-label={t('web.route_remove')}>×</button>
				</div>
			{/each}
			{#if adding === 'link'}
				{#if agentError}<p class="error small">{agentError}</p>{/if}
				{#if agentList === null}<p class="muted small">{t('web.loading')}</p>{/if}
				{#each agentList ?? [] as a (a.id)}
					<button type="button" class="pick" onclick={() => addLink(a)}>{a.name}{a.organization_name ? ` · ${a.organization_name}` : ''}{a.online ? '' : ` · ${t('web.route_offline')}`}</button>
				{/each}
				<button type="button" class="link" onclick={() => (adding = '')}>{t('web.cancel')}</button>
			{:else if adding === 'ssh'}
				<select onchange={(e) => addSsh(e.currentTarget.value)}>
					<option value="">{t('web.route_pick_ssh')}</option>
					{#each sshSessions as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
				</select>
				<button type="button" class="link" onclick={() => (adding = '')}>{t('web.cancel')}</button>
			{:else if adding === 'proxy'}
				<!-- Enter in a field adds the proxy rather than saving the session. -->
				<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
				<div class="proxy-form" role="group" aria-label={t('web.route_add_proxy')} onkeydown={(e) => e.key === 'Enter' && (e.preventDefault(), addProxy())}>
					<label>
						<span>{t('web.route_proxy_type')}</span>
						<select bind:value={proxyForm.type} onchange={proxyTypeChanged}>
							{#each PROXY_TYPES as [value, label] (value)}<option {value}>{label}</option>{/each}
						</select>
					</label>
					<label class="grow">
						<span>{t('web.edit_host')}</span>
						<input bind:value={proxyForm.host} autocomplete="off" spellcheck="false" />
					</label>
					<label class="port">
						<span>{t('web.edit_port')}</span>
						<input type="number" min="1" max="65535" bind:value={proxyForm.port} />
					</label>
					<label class="grow">
						<span>{t('web.edit_username')}</span>
						<input bind:value={proxyForm.username} autocomplete="off" data-1p-ignore spellcheck="false" />
					</label>
					{#if proxyForm.type !== 'socks4'}
						<label class="grow">
							<span>{t('web.edit_password')}</span>
							<input type="password" bind:value={proxyForm.password} autocomplete="off" data-1p-ignore />
						</label>
					{/if}
				</div>
				<div class="row">
					<button type="button" onclick={addProxy} disabled={!proxyForm.host.trim()}>{t('web.route_proxy_add')}</button>
					<button type="button" class="link" onclick={() => (adding = '')}>{t('web.cancel')}</button>
				</div>
			{:else}
				<div class="row">
					<button type="button" onclick={() => startAdd('link')}>{t('web.route_add_link')}</button>
					<button type="button" onclick={() => startAdd('ssh')}>{t('web.route_add_ssh')}</button>
					<button type="button" onclick={() => startAdd('proxy')}>{t('web.route_add_proxy')}</button>
				</div>
			{/if}
		</div>
		<label class="wide">
			<span>{t('web.edit_folder')}</span>
			<select bind:value={folder}>
				<option value="">{t('web.edit_no_folder')}</option>
				{#each folderChoices as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
			</select>
		</label>
		<label class="wide">
			<span>{t('web.edit_tags')}</span>
			<input bind:value={tags} placeholder={t('web.edit_tags_hint')} />
		</label>
		<div class="wide"><TabColors bind:value={tabColor} inherited={inheritedColor} /></div>
		{#if (shownKind === 'ssh' && !files) || shownKind === 'telnet'}
			<details class="wide more">
				<summary>{t('web.edit_terminal')}</summary>
				<div class="grid">
					{#if shownKind === 'ssh'}
						<label>
							<span>{t('session.term_type')}</span>
							<input list="web-term-types" bind:value={termType} placeholder="xterm-256color" spellcheck="false" autocapitalize="off" autocomplete="off" />
							<datalist id="web-term-types">{#each TERMINAL_TYPES as tt (tt)}<option value={tt}></option>{/each}</datalist>
						</label>
						<label>
							<span>{t('session.telnet_backspace')}</span>
							<select bind:value={backspace}>
								<option value="">DEL (^?, ASCII 127)</option>
								<option value="ctrlh">Ctrl+H (^H, ASCII 8)</option>
							</select>
						</label>
						<small class="hint wide">{t('session.term_type_hint')}</small>
						<label>
							<span>{t('session.monitoring')}</span>
							<select bind:value={monitoring}>
								<option value={null}>{t(monitoringDefault ? 'session.monitoring_default_on' : 'session.monitoring_default_off')}</option>
								<option value={true}>{t('session.monitoring_on')}</option>
								<option value={false}>{t('session.monitoring_off')}</option>
							</select>
						</label>
					{:else}
						<label class="wide">
							<span>{t('session.telnet_mode')}</span>
							<select bind:value={telnetMode}>
								<option value="active">{t('session.telnet_mode_active')}</option>
								<option value="passive">{t('session.telnet_mode_passive')}</option>
								<option value="raw">{t('session.telnet_mode_raw')}</option>
							</select>
							<small class="hint">{t('session.telnet_mode_hint')}</small>
						</label>
						<label>
							<span>{t('session.telnet_enter')}</span>
							<select bind:value={telnetNewline}>
								<option value="crlf">CR LF</option>
								<option value="cr">CR</option>
								<option value="lf">LF</option>
							</select>
						</label>
						<label>
							<span>{t('session.telnet_backspace')}</span>
							<select bind:value={telnetBackspace}>
								<option value="del">DEL (^?)</option>
								<option value="ctrlh">Ctrl+H (^H)</option>
							</select>
						</label>
						<small class="hint wide">{t('session.telnet_keys_hint')}</small>
					{/if}
					<label>
						<span>{t('cursor.session_label')}</span>
						<select bind:value={cursorStyle}>
							<option value="">{t('cursor.session_default', { style: t(`cursor.style_${prefs.cursorStyle}`) })}</option>
							<option value="block">{t('cursor.style_block')}</option>
							<option value="underline">{t('cursor.style_underline')}</option>
							<option value="bar">{t('cursor.style_bar')}</option>
						</select>
					</label>
					<label>
						<span>{t('cursor.blink')}</span>
						<select bind:value={cursorBlink}>
							<option value="">{prefs.cursorBlink ? t('cursor.blink_default_on') : t('cursor.blink_default_off')}</option>
							<option value="on">{t('cursor.blink_on')}</option>
							<option value="off">{t('cursor.blink_off')}</option>
						</select>
					</label>
					<label class="wide">
						<span>{t('termtheme.session_title')}</span>
						<TermThemeSelect bind:value={terminalTheme} defaultLabel={t('termtheme.session_default')} />
					</label>
				</div>
			</details>
		{:else if shownKind === 'rdp'}
			<details class="wide more">
				<summary>{t('session.rdp_more')}</summary>
				<div class="grid">
					<label class="wide">
						<span>{t('session.rdp_clipboard')}</span>
						<select bind:value={rdpClipboard}>
							<option value="">{t('session.rdp_clipboard_all')}</option>
							<option value="text">{t('session.rdp_clipboard_text')}</option>
							<option value="off">{t('session.rdp_clipboard_off')}</option>
						</select>
						<small class="hint">{t('session.rdp_clipboard_hint')}</small>
					</label>
					<label>
						<span>{t('session.rdp_resolution')}</span>
						<select bind:value={rdpResolution}>
							<option value="">{t('session.rdp_resolution_fit')}</option>
							{#each resolutionChoices as r (r)}<option value={r}>{r.replace('x', ' × ')}</option>{/each}
						</select>
					</label>
					<label>
						<span>{t('session.rdp_colors')}</span>
						<select bind:value={rdpColors}>
							<option value="">{t('session.rdp_colors_32')}</option>
							<option value="16">{t('session.rdp_colors_16')}</option>
						</select>
					</label>
					<label>
						<span>{t('session.rdp_keyboard')}</span>
						<select bind:value={rdpKeyboard}>
							<option value="">{t('session.rdp_keyboard_default')}</option>
							{#each keyboardChoices as [id, label] (id)}<option value={id}>{label}</option>{/each}
						</select>
					</label>
					<label>
						<span>{t('session.rdp_performance')}</span>
						<select bind:value={rdpPerformance}>
							<option value="">{t('session.rdp_performance_default')}</option>
							<option value="fast">{t('session.rdp_performance_fast')}</option>
							<option value="best">{t('session.rdp_performance_best')}</option>
						</select>
					</label>
					<label>
						<span>{t('session.rdp_sound')}</span>
						<select bind:value={rdpSound}>
							<option value="">{t('session.rdp_sound_here')}</option>
							<option value="off">{t('session.rdp_sound_off')}</option>
						</select>
					</label>
					<label class="check">
						<input type="checkbox" bind:checked={rdpAdmin} />
						<span>{t('session.rdp_admin')}</span>
					</label>
					{#if !rdpRemoteApp}
						<label class="wide">
							<span>{t('session.rdp_program')}</span>
							<input bind:value={rdpProgram} spellcheck="false" autocomplete="off" />
							<small class="hint">{t('session.rdp_program_hint')}</small>
						</label>
						{#if rdpProgram.trim()}
							<label class="wide">
								<span>{t('session.rdp_program_dir')}</span>
								<input bind:value={rdpWorkDir} spellcheck="false" autocomplete="off" />
							</label>
						{/if}
					{/if}
				</div>
			</details>
		{:else if shownKind === 'vnc'}
			<label class="wide">
				<span>{t('session.vnc_encryption')}</span>
				<select bind:value={vncEncryption}>
					<option value="">{t('session.vnc_encryption_none')}</option>
					<option value="vencrypt">{t('session.vnc_encryption_vencrypt')}</option>
					<option value="tls">{t('session.vnc_encryption_tls')}</option>
				</select>
				<small class="hint">{vncEncryption ? t('web.edit_vnc_encryption_web') : t('session.vnc_encryption_none_hint')}</small>
			</label>
		{/if}
		<label class="wide">
			<span>{t('web.edit_notes')}</span>
			<textarea rows="3" bind:value={notes}></textarea>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={favorite} />
			<span>{t('web.edit_favorite')}</span>
		</label>
	</div>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="row">
		<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
		<button type="button" onclick={oncancel} disabled={busy}>{t('web.cancel')}</button>
	</div>
</form>

<style>
	.editor {
		max-width: 620px;
		margin: 0 auto;
		align-items: stretch;
	}
	.grid {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 10px 14px;
	}
	.wide {
		grid-column: 1 / -1;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	label.check {
		flex-direction: row;
		align-items: center;
		gap: 8px;
		color: inherit;
		font-size: 13px;
	}
	input:not([type='checkbox']),
	select,
	textarea {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
	}
	textarea {
		resize: vertical;
	}
	input[type='checkbox'] {
		width: auto;
	}
	h2 {
		margin: 0;
	}
	p {
		margin: 0;
	}
	.row {
		display: flex;
		gap: 8px;
	}
	.route {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 13px;
	}
	.route .label {
		font-size: 12px;
		color: var(--text-2);
	}
	.step {
		display: flex;
		align-items: center;
		gap: 4px;
		border: 1px solid var(--border);
		border-radius: 6px;
		padding: 3px 3px 3px 8px;
	}
	.step-name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.step button {
		padding: 2px 8px;
	}
	.pick {
		text-align: left;
	}
	.proxy-form {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.proxy-form label {
		display: flex;
		flex-direction: column;
		gap: 2px;
		font-size: 12px;
		color: var(--text-2);
	}
	.proxy-form .grow {
		flex: 1 1 140px;
		min-width: 0;
	}
	.proxy-form .port {
		width: 90px;
	}
	.row {
		flex-wrap: wrap;
	}
	.small {
		font-size: 12px;
	}
	.hint {
		font-size: 11.5px;
		color: var(--text-2);
		line-height: 1.35;
	}
	.more {
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 6px 10px;
	}
	.more summary {
		cursor: pointer;
		font-size: 13px;
		padding: 2px 0;
	}
	.more[open] summary {
		margin-bottom: 8px;
	}
	@media (max-width: 560px) {
		.grid {
			grid-template-columns: 1fr;
		}
	}
</style>
