<script lang="ts">
	import { getEnabledDevopsTools, type DevopsToolId } from '#lib/state/devops.svelte.js';
	import { openDevopsTab } from '#lib/state/navigation.svelte.js';
	import { clustersChanged } from '#lib/state/k8s.svelte.js';
	import { hostsChanged } from '#lib/state/containers.svelte.js';
	import * as dbState from '#lib/state/db.svelte.js';
	import ClusterEditor from '#lib/components/k8s/ClusterEditor.svelte';
	import HostEditor from '#lib/components/containers/HostEditor.svelte';
	import ConnectionEditor from '#lib/components/db/ConnectionEditor.svelte';
	import AnsibleProjectEditor from '#lib/components/ansible/AnsibleProjectEditor.svelte';
	import TofuProjectEditor from '#lib/components/tofu/TofuProjectEditor.svelte';
	import * as ansibleState from '#lib/state/ansible.svelte.js';
	import * as tofuState from '#lib/state/tofu.svelte.js';
	import { addToast as toastDevops } from '#lib/state/toasts.svelte.js';

	import { wireguardProfiles } from '#lib/state/wireguard.svelte.js';
	import { untrack } from 'svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import KeyPicker from './KeyPicker.svelte';
	import OsIconSelect from './OsIconSelect.svelte';
	import { RDP_INTERVALS, RDP_KEYBOARDS, RDP_RESOLUTIONS, RDP_SCALES, rdpIntervalLabel } from '#lib/sessions/rdp-choices.js';
	import { osChoices } from '#lib/data/distro-icons.js';
	import Input from '#lib/components/shared/Input.svelte';
	import { sessionCreate, sessionList, sessionUpdate, sessionKind, wslListDistros, type SessionConfig, type SessionKind, type AuthMethod, type JumpHostConfig, type Folder, type SshOptions, type CustomField, type TmuxSetting, type X11DesktopKind, X11_DESKTOPS, type TerminalOptions, TERMINAL_TYPES, TERMINAL_ENCODINGS, type ConnectMode, type SessionAddress, type WebOptions, type WebLogin, type WebCert, type WakeOnLan, type FilesProtocol, type FtpOptions, type VncOptions, type BmcVnc, webSessionCertAdd, webSessionCertRemove, webSessionClearData } from '#lib/ipc/sessions.js';
	import { BMC_VNC_PORT } from '#lib/sessions/bmc-console.js';
	import { formatMac, parseMac } from '#lib/net/tools.js';
	import { defaultSessionName, folderTmux, tmuxTool, validTmuxName, type TmuxTool } from '#lib/terminal/tmux.js';
	import { isIos, isMobile, isWindows } from '#lib/platform.js';

	/** From this window width the editor is wide, with two columns. */
	const WIDE_MIN_WINDOW = 1000;
	const WIDE_DIALOG = '940px';
	/** One height whatever the protocol, so switching protocols does not
	 *  resize the dialog and move its headers. */
	const DIALOG_HEIGHT = 'min(85vh, 880px)';
	import { APP_FILES_SHARE } from '#lib/ipc/rdp.js';
	import SshOptionsSection from './SshOptionsSection.svelte';
	import SessionHostKeys from './SessionHostKeys.svelte';
	import PasswordHistory from './PasswordHistory.svelte';
	import SessionAddresses, { type AddressRow } from './SessionAddresses.svelte';
	import Disclosure from '#lib/components/shared/Disclosure.svelte';
	import TerminalThemeList from '#lib/components/terminal/TerminalThemeList.svelte';
	import { findTerminalTheme, terminalPalette } from '#lib/state/terminal-themes.svelte.js';
	import { setSessionTerminalTheme, setSessionMonitoring, setSessionCursor } from '#lib/state/tabs.svelte.js';
	import { getSettings } from '#lib/state/settings.svelte.js';
	import SecretRefField from '#lib/components/pwmanager/SecretRefField.svelte';
	import type { EntrySummary, SecretRef } from '#lib/ipc/pwmanager.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { folderPath } from '#lib/sessions/folder-tree.js';
	import { open as openDialog } from '@tauri-apps/plugin-dialog';
	import { savedCredentialList, credentialsFor, credentialFolderList, groupByFolder, PERSONAL_LOGIN, type SavedCredential, type CredentialFolder } from '#lib/ipc/savedCredentials.js';
	import { DEFAULT_TELNET_OPTIONS, type TelnetOptions } from '#lib/ipc/telnet.js';
	import { DEFAULT_SERIAL_OPTIONS, SERIAL_BAUD_RATES, serialListPorts, type SerialOptions, type SerialPortInfo } from '#lib/ipc/serial.js';
	import type { SpiceOptions } from '#lib/ipc/spice.js';
	import type { ProxmoxOptions } from '#lib/ipc/proxmox.js';
	import { S3_PROVIDERS, type S3Options } from '#lib/ipc/s3.js';
	import { MQTT_PORTS, type MqttOptions } from '#lib/ipc/mqtt.js';
	import { parseResolution, type RdpOptions } from '#lib/ipc/rdp.js';
	import type { HistoryMode } from '#lib/ipc/history.js';
	import type { CursorStyle } from '#lib/terminal/cursor.js';
	import { jumpChainToSave } from '#lib/utils/route.js';

	interface Props {
		open: boolean;
		editSession?: SessionConfig;
		vaultId?: string | null; // Which vault to save to (null = private)
		folders?: Folder[];
		/** The folder a new session starts in (a folder's "New session here"). */
		folderId?: string | null;
		/** A session to copy: the form starts as it, and Save makes a new one. */
		cloneSession?: SessionConfig;
		onsave?: () => void;
	}

	let { open = $bindable(), editSession, vaultId = null, folders = [], folderId = null, cloneSession, onsave }: Props = $props();
	/** The session the form was filled from: the one edited, or the one copied. */
	let source = $derived(editSession ?? cloneSession);

	/**
	 * SSH or RDP. The two share a name, a host, a port and a username; RDP has
	 * a password and a logon domain and nothing else, because keys, agents,
	 * jump hosts, proxies and login shells are all SSH ideas. Switching moves
	 * the port between the two defaults only if it still is one.
	 *
	 * VNC has less still: a password, and a user name only for a Mac, which
	 * logs in with a macOS account instead of a VNC password. What it has
	 * instead is the way in: VNC is not encrypted, so it can go through an
	 * SSH session saved here.
	 */
	/** What the protocol buttons pick: a session kind, or SFTP or SCP (SSH). */
	type Protocol = SessionKind | FilesProtocol;
	let kind = $state<SessionKind>('ssh');
	/** An SSH session that opens in the file manager: over SFTP or SCP. */
	let filesProto = $state<'' | FilesProtocol>('');
	/** FTP: '' explicit TLS (required), 'implicit' or 'none'. */
	let ftpTls = $state<'' | 'implicit' | 'none'>('');
	/** A server management session's VNC server (an iDRAC's). */
	let bmcVncPort = $state('');
	let bmcVncPassword = $state('');
	let bmcVncTls = $state(false);
	function bmcVncToSave(): BmcVnc | null {
		const port = Number.parseInt(bmcVncPort, 10);
		const v: BmcVnc = {
			port: port > 0 && port < 65536 && port !== BMC_VNC_PORT ? port : null,
			tls: bmcVncTls,
			password: bmcVncPassword || null,
		};
		return v.port || v.tls || v.password ? v : null;
	}
	/* A Proxmox session: the realm a user name without one logs in to, and
	 * an API token for the pages (the consoles still need the user login). */
	const PVE_REALMS = ['pam', 'pve', 'pbs'];
	let pveRealm = $state('pam');
	let pveRealmOther = $state('');
	let pveTokenId = $state('');
	let pveTokenSecret = $state('');
	function fillProxmox(o: ProxmoxOptions | null): void {
		const realm = o?.realm || 'pam';
		pveRealm = PVE_REALMS.includes(realm) ? realm : 'other';
		pveRealmOther = PVE_REALMS.includes(realm) ? '' : realm;
		pveTokenId = o?.token_id ?? '';
		pveTokenSecret = o?.token_secret ?? '';
	}
	function proxmoxOptionsToSave(): ProxmoxOptions {
		const realm = pveRealm === 'other' ? pveRealmOther.trim() : pveRealm;
		const id = pveTokenId.trim();
		return { realm: realm || null, token_id: id || null, token_secret: id ? pveTokenSecret.trim() || null : null };
	}
	/* An S3 session: the region it signs for, how buckets are addressed,
	 * the bucket it opens in, and plain HTTP for a store on this network. */
	let s3Region = $state('');
	let s3Style = $state<'' | 'path' | 'virtual'>('');
	let s3Bucket = $state('');
	let s3Http = $state(false);
	let s3Certs: string[] = [];
	function fillS3(o: S3Options | null): void {
		s3Region = o?.region ?? '';
		s3Style = o?.path_style == null ? '' : o.path_style ? 'path' : 'virtual';
		s3Bucket = o?.bucket ?? '';
		s3Http = o?.http ?? false;
		s3Certs = o?.certs ?? [];
	}
	function s3OptionsToSave(): S3Options {
		return {
			region: s3Region.trim() || null,
			path_style: s3Style === '' ? null : s3Style === 'path',
			bucket: s3Bucket.trim().replace(/^\/+|\/+$/g, '') || null,
			http: s3Http,
			certs: s3Certs,
		};
	}
	/** A provider preset: its usual host and port. */
	function pickS3Provider(id: string): void {
		const p = S3_PROVIDERS.find((x) => x.id === id);
		if (!p) return;
		host = p.host;
		portStr = String(p.port);
		s3Http = !!p.http;
		if (p.id === 'minio' && s3Style === '') s3Style = 'path';
	}
	/** Plain HTTP or HTTPS; the port follows between 80 and 443 unless typed in. */
	function setS3Http(next: boolean): void {
		// A number once typed into (the port field is type=number).
		const cur = String(portStr ?? '').trim();
		if (cur === '80' || cur === '443' || cur === '') portStr = next ? '80' : '443';
		s3Http = next;
	}
	/* An MQTT session: how it reaches the broker, what it subscribes to,
	 * and a client certificate for brokers that want one. */
	let mqttTransport = $state<'tcp' | 'tls' | 'ws' | 'wss'>('tcp');
	let mqttWsPath = $state('');
	let mqttClientId = $state('');
	let mqttKeepAlive = $state('');
	let mqttSubscriptions = $state('');
	let mqttClientCert = $state('');
	let mqttClientKey = $state('');
	function fillMqtt(o: MqttOptions | null): void {
		const tr = o?.transport ?? 'tcp';
		mqttTransport = tr === 'tls' || tr === 'ws' || tr === 'wss' ? tr : 'tcp';
		mqttWsPath = o?.ws_path ?? '';
		mqttClientId = o?.client_id ?? '';
		mqttKeepAlive = o?.keep_alive ? String(o.keep_alive) : '';
		mqttSubscriptions = (o?.subscriptions ?? []).join('\n');
		mqttClientCert = o?.client_cert ?? '';
		mqttClientKey = o?.client_key ?? '';
	}
	function mqttOptionsToSave(): MqttOptions {
		const ka = Number.parseInt(mqttKeepAlive, 10);
		const secure = mqttTransport === 'tls' || mqttTransport === 'wss';
		const ws = mqttTransport === 'ws' || mqttTransport === 'wss';
		return {
			transport: mqttTransport === 'tcp' ? null : mqttTransport,
			ws_path: ws && mqttWsPath.trim() ? mqttWsPath.trim() : null,
			client_id: mqttClientId.trim() || null,
			keep_alive: ka > 0 && ka <= 65535 ? ka : null,
			subscriptions: mqttSubscriptions.split('\n').map((s) => s.trim()).filter(Boolean),
			client_cert: secure && mqttClientCert.trim() ? mqttClientCert.trim() + '\n' : null,
			client_key: secure && mqttClientKey.trim() ? mqttClientKey.trim() + '\n' : null,
		};
	}
	/** The transport; the port follows its usual one unless typed in. */
	function setMqttTransport(next: 'tcp' | 'tls' | 'ws' | 'wss'): void {
		const usual = Object.values(MQTT_PORTS).map(String);
		if (usual.includes(portStr) || portStr.trim() === '') portStr = String(MQTT_PORTS[next]);
		mqttTransport = next;
	}
	/** The protocol as the editor shows it: SFTP and SCP are SSH underneath. */
	let proto = $derived<Protocol>(filesProto || kind);
	/** An SSH session that opens a terminal (not SFTP or SCP). */
	let termSsh = $derived(kind === 'ssh' && !filesProto);
	let domain = $state('');
	/** RDP only: the protocol cannot say what the machine is (xrdp claims to be Windows), so the user does. */
	let os = $state<'windows' | 'linux' | 'gnome'>('windows');
	// The OS found on the last connect is kept for good; Clear forgets it, so
	// the next connect looks again. (From the ReachQ fork by CPTProgrammer.)
	let osCleared = $state(false);
	// An icon picked by hand ('' = found on connect for SSH, none otherwise).
	// A picked one is kept: connecting never replaces it.
	let osChoice = $state('');
	const osOptions = osChoices();
	let autoOs = $derived(source && !source.os_manual && kind === sessionKind(source) && !osCleared ? (source.detected_os ?? '') : '');
	let osTitle = (id: string) => (id === 'unknown' ? t('session.os_none') : (osOptions.find((o) => o.id === id)?.title ?? id));
	// The OS icon list: Automatic (SSH only, showing what was detected), No
	// icon, a value no logo covers (kept as typed), then every logo.
	let osIconOptions = $derived([
		...(kind === 'ssh'
			? [
					{ value: '', label: autoOs ? t('session.os_auto_detected', { os: osTitle(autoOs) }) : t('session.os_auto'), osId: autoOs || null },
					{ value: 'unknown', label: t('session.os_none'), osId: null }
				]
			: [{ value: '', label: t('session.os_none'), osId: null }]),
		...(osChoice && osChoice !== 'unknown' && !osOptions.some((o) => o.id === osChoice) ? [{ value: osChoice, label: osChoice, osId: osChoice }] : []),
		...osOptions.map((o) => ({ value: o.id, label: o.title, osId: o.id }))
	]);
	let sharePath = $state('');
	/** iPhone and iPad: no folder can be named, the app's own folder in Files can be shared. */
	const onIos = isIos();
	/** What the RDP clipboard carries: '' for everything, 'text' for no files, 'off'. */
	let rdpClipboard = $state<'' | 'text' | 'off'>('');
	let rdpClient = $state<'ironrdp' | 'freerdp'>('ironrdp');
	let rdpForwardLockKeys = $state(true);
	/** RDP only: the session's own settings, as the form shows them ('' = default). */
	let rdpResolution = $state('');
	let rdpScale = $state('');
	let rdpColors = $state('');
	let rdpKeyboard = $state('');
	let rdpSound = $state('');
	let rdpAudioQuality = $state('');
	let rdpPerformance = $state('');
	let rdpCompression = $state(true);
	let rdpKeepalive = $state('');
	let rdpJiggler = $state('');
	let rdpAdmin = $state(false);
	/** More local folders shared as drives (desktops), and every local drive. */
	let rdpDrives = $state<string[]>([]);
	let rdpAllDrives = $state(false);
	/** '' for NTLM, 'kerberos' for Kerberos with NTLM as the fallback. */
	let rdpAuth = $state<'' | 'kerberos'>('');
	let rdpKdc = $state('');
	/** An RD Gateway to connect through, and how. */
	let rdpGateway = $state('');
	let rdpGatewayDetect = $state(false);
	let rdpGatewayRpc = $state(false);
	/** The gateway's own login; off: the session's. */
	let rdpGatewayOwnLogin = $state(false);
	let rdpGatewayUser = $state('');
	let rdpGatewayPassword = $state('');
	let rdpProgram = $state('');
	let rdpWorkDir = $state('');
	let rdpRemoteApp = $state(false);
	/** RemoteApp: its windows in the tab, or each in a window of its own. */
	let rdpAppWindows = $state<'' | 'separate'>('');
	let rdpAppArgs = $state('');
	/** The SSH port of Open file manager (SFTP on the same host); '' for 22. */
	let rdpSftpPort = $state('');
	/** A saved size or scale not in the lists still shows as itself. */
	const rdpResolutionChoices = $derived(rdpResolution && !RDP_RESOLUTIONS.includes(rdpResolution) ? [rdpResolution, ...RDP_RESOLUTIONS] : RDP_RESOLUTIONS);
	const rdpScaleChoices = $derived(rdpScale && !RDP_SCALES.includes(rdpScale) ? [...RDP_SCALES, rdpScale] : RDP_SCALES);

	function fillRdpOptions(o: RdpOptions | null | undefined): void {
		rdpResolution = o?.resolution ?? '';
		rdpScale = o?.scale ? String(o.scale) : '';
		rdpColors = o?.color_depth ? String(o.color_depth) : '';
		rdpKeyboard = o?.keyboard_layout ? o.keyboard_layout.toString(16).toUpperCase().padStart(4, '0') : '';
		rdpSound = o?.sound ?? '';
		rdpAudioQuality = o?.audio_quality ?? '';
		rdpPerformance = o?.performance ?? '';
		rdpCompression = o?.compression !== false;
		rdpKeepalive = o?.keepalive ? String(o.keepalive) : '';
		rdpJiggler = o?.jiggler ? String(o.jiggler) : '';
		rdpAdmin = o?.admin === true;
		rdpDrives = [...(o?.drives ?? [])];
		rdpAllDrives = o?.all_drives === true;
		rdpAuth = o?.auth === 'kerberos' ? 'kerberos' : '';
		rdpKdc = o?.kdc ?? '';
		rdpGateway = o?.gateway ?? '';
		rdpGatewayDetect = o?.gateway_detect === true;
		rdpGatewayRpc = o?.gateway_rpc === true;
		rdpGatewayOwnLogin = !!o?.gateway_user;
		rdpGatewayUser = o?.gateway_user ?? '';
		rdpGatewayPassword = o?.gateway_password ?? '';
		rdpProgram = o?.program ?? '';
		rdpWorkDir = o?.work_dir ?? '';
		rdpRemoteApp = o?.remote_app === true;
		rdpAppWindows = o?.app_windows === 'separate' ? 'separate' : '';
		rdpAppArgs = o?.app_args ?? '';
		rdpSftpPort = o?.files_port ? String(o.files_port) : '';
	}

	function sftpPortToSave(): number | null {
		const p = Number(rdpSftpPort.trim());
		return Number.isInteger(p) && p > 0 && p < 65536 && p !== 22 ? p : null;
	}

	/** The settings as saved; null when all are the defaults. */
	function rdpOptionsToSave(): RdpOptions | null {
		const num = (v: string) => (v ? Number(v) : null);
		const o: RdpOptions = {
			resolution: parseResolution(rdpResolution) ? rdpResolution : null,
			scale: num(rdpScale),
			color_depth: num(rdpColors),
			keyboard_layout: rdpKeyboard ? parseInt(rdpKeyboard, 16) : null,
			sound: rdpSound === 'off' ? 'off' : null,
			audio_quality: (rdpAudioQuality || null) as RdpOptions['audio_quality'],
			performance: (rdpPerformance || null) as RdpOptions['performance'],
			compression: rdpCompression ? null : false,
			keepalive: num(rdpKeepalive),
			jiggler: num(rdpJiggler),
			admin: rdpAdmin || null,
			drives: rdpDrives.map((d) => d.trim()).filter(Boolean).length ? rdpDrives.map((d) => d.trim()).filter(Boolean) : null,
			all_drives: rdpAllDrives || null,
			auth: rdpAuth || null,
			kdc: rdpAuth && rdpKdc.trim() ? rdpKdc.trim() : null,
			...gatewayToSave(),
			program: rdpProgram.trim() || null,
			work_dir: rdpProgram.trim() ? rdpWorkDir.trim() || null : null,
			remote_app: rdpProgram.trim() && rdpRemoteApp ? true : null,
			app_args: rdpProgram.trim() && rdpRemoteApp ? rdpAppArgs.trim() || null : null,
			app_windows: rdpProgram.trim() && rdpRemoteApp && rdpAppWindows ? rdpAppWindows : null,
			files_port: sftpPortToSave(),
		};
		return Object.values(o).some((v) => v !== null) ? o : null;
	}
	/** VNC only: the saved SSH session to go through, or '' for direct. */
	let viaSessionId = $state('');
	/** VNC only: `vencrypt`, `tls` or '' for none. */
	let vncEncryption = $state<'' | 'vencrypt' | 'tls'>('');
	let wslDistro = $state('');
	/** Telnet only: how it talks to the device. */
	let telnetOptions = $state<TelnetOptions>({ ...DEFAULT_TELNET_OPTIONS });
	/** SPICE only: the TLS port ('' for none), the CA and the certificate subject. */
	let spiceTlsPort = $state('');
	let spiceCa = $state('');
	let spiceSubject = $state('');
	/** Web only: see WebOptions. Certificates are changed by their own commands. */
	let webScheme = $state<'https' | 'http'>('https');
	let webPath = $state('');
	let webOpenIn = $state<'' | 'browser'>('');
	let webStorage = $state<'' | 'profile' | 'temporary'>('');
	let webProfile = $state('');
	let webLogin = $state<WebLogin>('auto');
	let webUserSel = $state('');
	let webPassSel = $state('');
	let webSubmitSel = $state('');
	let webSubmit = $state(true);
	let webPopups = $state(true);
	let webCerts = $state<WebCert[]>([]);
	let webCertTyped = $state('');
	let webCertError = $state('');
	let webDataCleared = $state(false);

	/** A whole address pasted into the host field is split into its parts. */
	function splitWebAddress(): void {
		const text = host.trim();
		if (!/^https?:\/\//i.test(text)) return;
		try {
			const u = new URL(text);
			webScheme = u.protocol === 'http:' ? 'http' : 'https';
			host = u.hostname.replace(/^\[|\]$/g, '');
			portStr = u.port || (webScheme === 'http' ? '80' : '443');
			const rest = `${u.pathname}${u.search}`;
			webPath = rest === '/' ? '' : rest;
		} catch {
			/* left as typed; the backend says what is wrong */
		}
	}

	function webToSave(): WebOptions {
		const o: WebOptions = {};
		if (webScheme === 'http') o.scheme = 'http';
		if (webPath.trim() && webPath.trim() !== '/') o.path = webPath.trim();
		if (webOpenIn) o.open_in = webOpenIn;
		if (webStorage === 'temporary') o.storage = 'temporary';
		if (webStorage === 'profile' && webProfile.trim()) {
			o.storage = 'profile';
			o.profile = webProfile.trim();
		}
		if (webLogin !== 'auto') o.login = webLogin;
		if (webLogin === 'custom') {
			o.username_selector = webUserSel.trim() || null;
			o.password_selector = webPassSel.trim() || null;
			o.submit_selector = webSubmitSel.trim() || null;
		}
		if (!webSubmit) o.submit = false;
		if (!webPopups) o.popups = false;
		return o;
	}

	async function addWebCert(): Promise<void> {
		if (!editSession) return;
		webCertError = '';
		try {
			webCerts = await webSessionCertAdd(editSession.id, webCertTyped, host.trim());
			webCertTyped = '';
		} catch (e) {
			webCertError = String(e);
		}
	}

	async function removeWebCert(fp?: string): Promise<void> {
		if (!editSession) return;
		try {
			webCerts = await webSessionCertRemove(editSession.id, fp);
		} catch (e) {
			webCertError = String(e);
		}
	}

	async function clearWebData(): Promise<void> {
		if (!editSession) return;
		webCertError = '';
		try {
			await webSessionClearData(editSession.id);
			webDataCleared = true;
		} catch (e) {
			webCertError = String(e);
		}
	}
	/** Serial only: line settings. The port name is kept in `host`. */
	let serialOptions = $state<SerialOptions>({ ...DEFAULT_SERIAL_OPTIONS });
	let serialPorts = $state<SerialPortInfo[]>([]);
	let serialPortsLoading = $state(false);
	/** The port is typed rather than picked (one the system does not list). */
	let serialPortTyped = $state(false);
	/** The speeds offered, with the session's own if it is not a usual one. */
	let baudRates = $derived(
		SERIAL_BAUD_RATES.includes(serialOptions.baud_rate) ? SERIAL_BAUD_RATES : [...SERIAL_BAUD_RATES, serialOptions.baud_rate].sort((a, b) => a - b)
	);
	let availableDistros = $state<string[]>([]);
	let sshSessions = $state<SessionConfig[]>([]);

	/**
	 * Which login the session uses: '' its folder's saved credential if one
	 * applies, else its own; OWN_LOGIN its own even then; or a saved
	 * credential's id. Only credentials in the session's vault are offered.
	 */
	const OWN_LOGIN = 'own';
	let credentialId = $state('');
	let allCredentials = $state<SavedCredential[]>([]);
	let sessionVault = $derived(source ? (source.vault_id ?? null) : vaultId);
	/** The folders this session can go in: its own vault's. One it is
	 *  already in from another vault (older versions allowed that) stays
	 *  listed so saving does not move it out unasked. */
	let vaultFolders = $derived(
		folders.filter((f) => (f.vault_id ?? null) === sessionVault || (!!source?.folder_id && f.id === source.folder_id))
	);
	let credentials = $derived(credentialsFor(allCredentials, sessionVault));
	let credentialFolders = $state<CredentialFolder[]>([]);
	let credentialGroups = $derived(groupByFolder(credentials, credentialFolders));

	$effect(() => {
		if (open) {
			savedCredentialList()
				.then((list) => (allCredentials = list))
				.catch(() => (allCredentials = []));
			credentialFolderList()
				.then((list) => (credentialFolders = list))
				.catch(() => (credentialFolders = []));
		}
	});

	/** The credential the nearest folder names, for the folder picked here. */
	let folderCredential = $derived.by(() => {
		const seen = new Set<string>();
		let id: string | null = folderIdStr || null;
		while (id && !seen.has(id)) {
			seen.add(id);
			const f = folders.find((x) => x.id === id);
			if (!f) return null;
			if (f.credential_id) {
				return { folder: f, credential: credentials.find((c) => c.id === f.credential_id) ?? null };
			}
			id = f.parent_id;
		}
		return null;
	});

	/** The kinds with a *Login* picker. Another kind (FTP, VNC…) keeps its
	 *  own fields even when a credential was picked before switching to it. */
	let takesCredential = $derived(kind === 'ssh' || kind === 'rdp' || kind === 'telnet' || kind === 'winbox' || kind === 'web' || kind === 'bmc' || kind === 'proxmox' || kind === 'mqtt' || kind === 's3');
	/** The session or the folder it takes its login from asks each person
	 *  for their own (only offered in a shared vault). Its login is then
	 *  nobody's here: only a user name is kept with the session. */
	let personalFromFolder = $derived(folderCredential?.folder.credential_id === PERSONAL_LOGIN);
	let personal = $derived(takesCredential && (credentialId === PERSONAL_LOGIN || (credentialId === '' && personalFromFolder)));
	/** What the reading person signs in with here, as the session was read. */
	let myPersonal = $derived.by(() => {
		const c = editSession?.credential;
		if (!c?.personal_target || c.missing) return null;
		return c.name || t('credential.personal_default_key');
	});
	/** The saved credential the login comes from; null: the fields below. */
	let usedCredential = $derived(
		!takesCredential || credentialId === OWN_LOGIN
			? null
			: credentialId
				? (credentials.find((c) => c.id === credentialId) ?? null)
				: (folderCredential?.credential ?? null)
	);

	/** The saved credential a jump host logs in with; null: its own fields. */
	function hopCredential(h: { credentialId: string }): SavedCredential | null {
		return h.credentialId ? (credentials.find((c) => c.id === h.credentialId) ?? null) : null;
	}

	/** The jump host asks each person for their own login (shared vault). */
	function hopPersonal(h: { credentialId: string }): boolean {
		return h.credentialId === PERSONAL_LOGIN;
	}

	/** What the reading person signs in to a jump host with, as read. */
	function myHopPersonal(h: (typeof jumpHops)[number]): string | null {
		const c = h.read?.credential;
		if (!hopPersonal(h) || !c?.personal_target || c.missing) return null;
		return c.name || t('credential.personal_default_key');
	}

	function pickHopCredential(h: (typeof jumpHops)[number], next: string): void {
		const wasFilled = !!h.read?.credential && !h.read.credential.missing;
		h.credentialId = next;
		if (wasFilled && !hopCredential(h)) {
			h.authType = 'Password';
			h.password = '';
			h.passwordRef = null;
			h.keyPassphrase = '';
			h.keyPassphraseRef = null;
		}
	}

	function pickCredential(next: string): void {
		// The fields held the credential's login when the session was read
		// with one; going back to the session's own shows it blank, so what
		// is saved is what is seen.
		const wasFilled = !!editSession?.credential && !editSession.credential.missing;
		credentialId = next;
		if (wasFilled && !usedCredential) {
			authType = 'Password';
			password = '';
			passwordRef = null;
			keyPassphrase = '';
			keyPassphraseRef = null;
		}
	}

	$effect(() => {
		if (open && kind === 'wsl') {
			wslListDistros()
				.then((list) => {
					availableDistros = list;
					if (list.length > 0) {
						if (!wslDistro || !list.includes(wslDistro)) {
							wslDistro = list[0];
						}
					}
				})
				.catch(() => (availableDistros = []));
		}
	});

	async function loadSerialPorts(): Promise<void> {
		serialPortsLoading = true;
		try {
			serialPorts = await serialListPorts();
		} catch {
			serialPorts = [];
		} finally {
			serialPortsLoading = false;
		}
		// A new session takes the first port found; a saved one keeps its own,
		// typed in when it is not plugged in now.
		untrack(() => {
			if (!host.trim() && serialPorts.length > 0) host = serialPorts[0].name;
			serialPortTyped = !!host.trim() && !serialPorts.some((p) => p.name === host);
			if (!host.trim() && serialPorts.length === 0) serialPortTyped = true;
		});
	}

	$effect(() => {
		if (open && kind === 'serial') void loadSerialPorts();
	});

	$effect(() => {
		if (open && (kind === 'vnc' || kind === 'spice' || kind === 'ssh')) {
			sessionList()
				.then((all) => (sshSessions = all.filter((s) => sessionKind(s) === 'ssh')))
				.catch(() => (sshSessions = []));
		}
	});

	let name = $state('');
	let host = $state('');
	let portStr = $state('22');
	let username = $state('root');
	// Other addresses of the same server (SSH), see SessionAddresses.
	let hostLabel = $state('');
	let addressRows = $state<AddressRow[]>([]);
	let addressMode = $state<ConnectMode>('auto');
	let addressCheck = $state<'' | 'on' | 'off'>('');
	const addressCheckToSave = () => (addressCheck === '' ? null : addressCheck === 'on');

	/** The other addresses as they are saved: rows without a host dropped. */
	function addressesToSave(): SessionAddress[] | null {
		if (kind !== 'ssh') return null;
		const list = addressRows
			.filter((r) => r.host.trim())
			.map((r) => {
				const p = parseInt(String(r.port), 10);
				const a: SessionAddress = { host: r.host.trim() };
				if (r.label.trim()) a.label = r.label.trim();
				if (p > 0 && p < 65536) a.port = p;
				if (r.wireguard) a.via_wireguard = r.wireguard;
				else if (r.via) a.via_session_id = r.via;
				else if (r.direct) a.direct = true;
				return a;
			});
		return list.length ? list : null;
	}

	const DEFAULT_PORT: Record<SessionKind, string> = { ssh: '22', rdp: '3389', vnc: '5900', spice: '5900', wsl: '0', telnet: '23', serial: '0', winbox: '8291', web: '443', ftp: '21', bmc: '443', proxmox: '8006', mqtt: '1883', s3: '443' };

	/** The session kinds by what they are, in the editor's first row. A group
	 *  with nothing to offer here (Transfers, until it has protocols) is not shown. */
	const KIND_GROUPS: { id: 'terminal' | 'desktop' | 'transfer' | 'other'; kinds: Protocol[] }[] = [
		{ id: 'terminal', kinds: ['ssh', 'telnet', 'serial', 'wsl'] },
		{ id: 'desktop', kinds: ['rdp', 'vnc', 'spice'] },
		// Files in the full-pane file manager; SFTP and SCP are SSH sessions.
		{ id: 'transfer', kinds: ['sftp', 'scp', 'ftp', 's3'] },
		// Neither a terminal nor a remote desktop: a server's management
		// controller over Redfish, a device's web page, an MQTT broker,
		// MikroTik's own app.
		{ id: 'other', kinds: ['web', 'bmc', 'proxmox', 'mqtt', 'winbox'] }
	];

	/** Whether this computer can open a kind. The one being edited always shows. */
	function kindAvailable(k: Protocol): boolean {
		if (k === proto) return true;
		// WinBox and serial ports are programs and ports on this computer: none on a phone.
		if (k === 'winbox' || k === 'serial') return !isMobile();
		if (k === 'wsl') return isWindows();
		return true;
	}

	let visibleGroups = $derived(KIND_GROUPS.filter((g) => g.kinds.some(kindAvailable)));
	let group = $derived(KIND_GROUPS.find((g) => g.kinds.includes(proto))?.id ?? 'terminal');
	let groupKinds = $derived((KIND_GROUPS.find((g) => g.id === group)?.kinds ?? []).filter(kindAvailable));

	/* New session's Databases and DevOps tabs: not session kinds but the way
	   to add what those workspaces hold (a database connection, a cluster, a
	   container host, a project). Each one's own editor is drawn in place, as
	   what they need (an engine, a kubeconfig, a project folder) differs too
	   much for one form; saving opens it in its tab. Only for a new session. */
	type ExtraTab = 'databases' | 'devops';
	let extraTab = $state<ExtraTab | null>(null);
	let devopsPicked = $derived(extraTab !== null);
	let devopsTools = $derived(getEnabledDevopsTools().filter((d) => d.id !== 'databases'));
	let devopsTool = $state<DevopsToolId>('kubernetes');
	let shownDevopsTool = $derived(devopsTools.find((d) => d.id === devopsTool)?.id ?? devopsTools[0]?.id ?? 'kubernetes');
	let showExtraTabs = $derived(!editSession && !cloneSession);
	$effect(() => {
		if (!open) extraTab = null;
	});

	function clusterAdded(c: { id: string; name: string }): void {
		clustersChanged();
		open = false;
		openDevopsTab('kubernetes', c.id, c.name);
	}

	function hostAdded(h: { id: string; name: string }): void {
		hostsChanged();
		open = false;
		openDevopsTab('containers', h.id, h.name);
	}

	async function connectionAdded(c: { id: string }): Promise<void> {
		open = false;
		openDevopsTab('databases');
		const info = await dbState.openConnection(c.id);
		if (info?.engine === 'redis') dbState.openRedis(c.id);
	}

	async function projectAdded(tool: 'ansible' | 'tofu', id: string): Promise<void> {
		const st = tool === 'ansible' ? ansibleState : tofuState;
		open = false;
		openDevopsTab(tool);
		// A run goes on in the open project; switching would hide it.
		if (st.isCommandRunning()) {
			toastDevops(t('devops.project_busy'), 'warning');
			return;
		}
		try {
			await st.openProject(id);
		} catch (e) {
			toastDevops(String(e), 'error');
		}
	}

	/** A group's tab: its first protocol, unless the session already is one of its. */
	function pickGroup(id: (typeof KIND_GROUPS)[number]['id']): void {
		extraTab = null;
		if (id === group) return;
		const first = KIND_GROUPS.find((g) => g.id === id)?.kinds.find(kindAvailable);
		if (first) setKind(first);
	}

	function setKind(picked: Protocol): void {
		if (picked === proto) return;
		const files = picked === 'sftp' || picked === 'scp' ? picked : '';
		const next: SessionKind = files ? 'ssh' : (picked as SessionKind);
		filesProto = files;
		if (next === kind) return;
		if (portStr === DEFAULT_PORT[kind] || portStr.trim() === '') portStr = DEFAULT_PORT[next];
		if (next !== 'ssh' && username === 'root') username = '';
		if (next === 'ssh' && username === '') username = 'root';
		if (next === 'winbox' && username === '') username = 'admin';
		if ((next === 'bmc' || next === 'proxmox') && username === '') username = 'root';
		// A VNC user name means a Mac's own login: not one carried over.
		if (next === 'vnc' || next === 'spice' || next === 'serial') username = '';
		// A port name is not a host name, nor the other way round.
		if (next === 'serial' || kind === 'serial') host = '';
		kind = next;
	}
	/** FTP's encryption; the port follows between 21 and 990 unless typed in. */
	function setFtpTls(next: '' | 'implicit' | 'none'): void {
		const want = next === 'implicit' ? '990' : '21';
		if (portStr === '21' || portStr === '990' || portStr.trim() === '') portStr = want;
		ftpTls = next;
	}
	/** 'Manager' is a password from a password manager: saved as a Password login with a reference. */
	let authType = $state<'Password' | 'Key' | 'Agent' | 'Manager'>('Password');
	let password = $state('');
	let keyPath = $state('');
	/** An imported key, used instead of keyPath. */
	let keyId = $state('');
	let keyPassphrase = $state('');
	/** Password-manager entries for the password and the passphrase; they win over the typed ones. */
	let passwordRef = $state<SecretRef | null>(null);
	let keyPassphraseRef = $state<SecretRef | null>(null);
	/** Key sessions: also offer the agent's keys if this key is refused. Off by default: see build_auth. */
	let tryAgentKeys = $state(false);
	let shell = $state('');
	let tagsStr = $state('');
	let folderIdStr = $state('');
	/** Documentation: free notes and named fields, like RDM's Documentation tab. */
	let notes = $state('');
	let customFields = $state<Array<CustomField & { shown: boolean }>>([]);
	let docsOpen = $state(false);
	let docsSummary = $derived.by(() => {
		const fields = customFields.filter((f) => f.name.trim() || f.value.trim()).length;
		const parts = [notes.trim() ? t('session.docs_has_notes') : '', fields ? t('session.docs_field_count', { count: String(fields) }) : ''].filter(Boolean);
		return parts.length ? parts.join(' · ') : t('session.docs_empty');
	});
	/** Wake-on-LAN: the machine's MAC and where the magic packet goes. */
	let wolMac = $state('');
	let wolBroadcast = $state('');
	let wolPort = $state('');
	let wolOpen = $state(false);
	let wolMacBad = $derived(wolMac.trim() !== '' && !parseMac(wolMac));
	let wolSummary = $derived(wolMac.trim() ? formatMac(wolMac.trim()) : t('session.wol_none'));
	function wolToSave(): WakeOnLan | null {
		if (!wolMac.trim() || kind === 'serial' || kind === 'wsl') return null;
		return { mac: formatMac(wolMac.trim()), broadcast: wolBroadcast.trim() || null, port: Number(wolPort) || null };
	}
	/** The terminal theme its tabs use; empty: the default from Settings. */
	let terminalTheme = $state('');
	/** The cursor in its tabs: '' the default from Settings. */
	let cursorChoice = $state<'' | CursorStyle>('');
	let blinkChoice = $state<'' | 'on' | 'off'>('');
	/** Server monitoring for its tabs: '' the default from Settings. */
	let monitoringChoice = $state<'' | 'on' | 'off'>('');
	/** What its tabs record into the session history; empty: the default from Settings. */
	let historyChoice = $state<'' | HistoryMode>('');
	/** SSH: start a desktop over X11 instead of a shell; '' for a terminal. */
	let x11Desktop = $state<'' | X11DesktopKind>('');
	let x11Command = $state('');
	/** SSH: terminal type, Backspace and encoding; empty is the default. */
	let termType = $state('');
	let backspaceChoice = $state<'' | 'ctrlh'>('');
	let encodingChoice = $state('');
	/** tmux on the server: '' as the folder says. See #lib/terminal/tmux. */
	let tmuxChoice = $state<'' | 'attach' | 'ask' | 'off'>('');
	let tmuxMouse = $state(false);
	let tmuxName = $state('');
	/** The program: tmux, Byobu or Zellij. */
	let tmuxProgram = $state<TmuxTool>('tmux');
	let tmuxFolderOn = $derived(folderTmux(folderIdStr || null, folders) === true);
	let tmuxOn = $derived(tmuxChoice === 'attach' || tmuxChoice === 'ask' || (tmuxChoice === '' && tmuxFolderOn));
	/** tmux runs on an SSH server, or inside a WSL distribution. */
	let tmuxKind = $derived((termSsh && !x11Desktop) || kind === 'wsl');
	let colorsOpen = $state(false);
	let colorsSummary = $derived(
		findTerminalTheme(terminalTheme)?.name ?? (terminalTheme ? t('termtheme.missing') : t('termtheme.session_default'))
	);
	let jumpEnabled = $state(false);
	/** The WireGuard profile the connection goes through; '' for none. SSH and Telnet. */
	let wireguardId = $state('');
	const wgProfiles = $derived(wireguardProfiles().map((p) => ({ id: p.id, name: p.name })));
	const wireguardKinds = ['ssh', 'telnet', 'rdp', 'vnc', 'spice', 'web', 'winbox', 'ftp', 'bmc', 'mqtt', 's3'];
	const wireguardToSave = () => (wireguardKinds.includes(kind) && wireguardId ? wireguardId : null);
	let jumpHops = $state<Array<{host: string; port: string; username: string; authType: 'Password' | 'Key' | 'Agent' | 'Manager'; password: string; keyPath: string; keyPassphrase: string; passwordRef: SecretRef | null; keyPassphraseRef: SecretRef | null; credentialId: string; read: JumpHostConfig | null}>>([]);
	let proxyEnabled = $state(false);
	let proxyType = $state<'socks5' | 'socks4' | 'http'>('socks5');
	let proxyHost = $state('127.0.0.1');
	let proxyPort = $state('9050');
	let proxyUsername = $state('');
	let proxyPassword = $state('');
	let proxyPasswordRef = $state<SecretRef | null>(null);
	/** ssh_config settings: imported files, lines set here, approvals. */
	let sshOptions = $state<SshOptions>({});
	let sshSection = $state<ReturnType<typeof SshOptionsSection> | undefined>();
	let saving = $state(false);
	let error = $state<string | undefined>();

	let isEditing = $derived(!!editSession);

	/** The window's width, for the two-column layout. */
	let windowWidth = $state(typeof window === 'undefined' ? 0 : window.innerWidth);
	/** Wide enough for two columns: the connection on the left, how the
	 *  session looks and is filed on the right. Never on a phone. */
	let wide = $derived(!isMobile() && windowWidth >= WIDE_MIN_WINDOW);
	/** Whether this kind opens in a terminal, so its right column holds
	 *  terminal settings too. */
	let opensTerminal = $derived(kind !== 'rdp' && kind !== 'vnc' && kind !== 'spice' && kind !== 'winbox' && kind !== 'web' && kind !== 'ftp' && kind !== 'bmc' && kind !== 'proxmox' && kind !== 'mqtt' && kind !== 's3' && !filesProto);
	let canSave = $derived(
		name.trim().length > 0 &&
		(kind === 'wsl' ? wslDistro.trim().length > 0 : host.trim().length > 0) &&
		(kind === 'vnc' || kind === 'spice' || kind === 'wsl' || kind === 'telnet' || kind === 'serial' || kind === 'web' || kind === 'ftp' || kind === 'mqtt' || !!usedCredential || personal || username.trim().length > 0) &&
		!saving
	);

	// Populate fields when editing, reset when creating.
	//
	// Only opening the editor, or a different session (or none, for a new
	// one), may fill the form again, so the filling runs untracked. Tracked,
	// it read state it had just written (docsOpen from notes and
	// customFields), ran itself again and again until Svelte gave up, and
	// each run put the fields back: every click in the editor was undone.
	$effect(() => {
		const session = editSession;
		const copy = cloneSession;
		if (!open) return;
		untrack(() => {
			fillForm(session ?? copy);
			if (!session && copy) startClone(copy);
		});
	});

	/**
	 * A copy starts as its original, under a new name. A login a saved
	 * credential filled in stays linked to that credential, but its secrets
	 * are not copied into the new session as its own.
	 */
	function startClone(copy: SessionConfig): void {
		name = t('session.clone_name', { name: copy.name });
		if (copy.credential && !copy.credential.missing) {
			authType = 'Password';
			password = '';
			passwordRef = null;
			keyPath = '';
			keyId = '';
			keyPassphrase = '';
			keyPassphraseRef = null;
		}
		for (const h of jumpHops) {
			if (h.read?.credential && !h.read.credential.missing) {
				h.authType = 'Password';
				h.password = '';
				h.passwordRef = null;
				h.keyPath = '';
				h.keyPassphrase = '';
				h.keyPassphraseRef = null;
			}
			h.read = null;
		}
	}

	function fillWeb(w: WebOptions | null): void {
		webScheme = w?.scheme === 'http' ? 'http' : 'https';
		webPath = w?.path ?? '';
		webOpenIn = w?.open_in ?? '';
		webStorage = w?.storage ?? '';
		webProfile = w?.profile ?? '';
		webLogin = w?.login ?? 'auto';
		webUserSel = w?.username_selector ?? '';
		webPassSel = w?.password_selector ?? '';
		webSubmitSel = w?.submit_selector ?? '';
		webSubmit = w?.submit !== false;
		webPopups = w?.popups !== false;
		webCerts = w?.certs ?? [];
		webCertTyped = '';
		webCertError = '';
		webDataCleared = false;
	}

	function fillForm(editSession: SessionConfig | undefined): void {
		osCleared = false;
		fillProxmox(editSession?.proxmox ?? null);
		fillS3(editSession?.s3 ?? null);
		fillMqtt(editSession?.mqtt ?? null);
		osChoice = editSession?.os_manual ? (editSession.detected_os ?? '') : '';
		if (editSession) {
			kind = sessionKind(editSession);
			filesProto = kind === 'ssh' ? (editSession.files ?? '') : '';
			ftpTls = editSession.ftp?.tls ?? '';
			bmcVncPort = editSession.bmc?.vnc?.port ? String(editSession.bmc.vnc.port) : '';
			bmcVncPassword = editSession.bmc?.vnc?.password ?? '';
			bmcVncTls = editSession.bmc?.vnc?.tls ?? false;
			domain = editSession.domain ?? '';
			os = editSession.detected_os === 'linux' || editSession.detected_os === 'gnome' ? editSession.detected_os : 'windows';
			sharePath = editSession.share_path ?? '';
			rdpClipboard = editSession.rdp_clipboard ?? '';
			rdpClient = editSession.rdp_use_freerdp ? 'freerdp' : 'ironrdp';
			rdpForwardLockKeys = editSession.rdp_forward_lock_keys ?? true;
			fillRdpOptions(editSession.rdp);
			viaSessionId = editSession.via_session_id ?? '';
			vncEncryption = editSession.vnc?.encryption ?? '';
			wslDistro = editSession.wsl_distro ?? '';
			telnetOptions = { ...DEFAULT_TELNET_OPTIONS, ...(editSession.telnet ?? {}) };
			serialOptions = { ...DEFAULT_SERIAL_OPTIONS, ...(editSession.serial ?? {}) };
			spiceTlsPort = editSession.spice?.tls_port ? String(editSession.spice.tls_port) : '';
			spiceCa = editSession.spice?.ca ?? '';
			spiceSubject = editSession.spice?.host_subject ?? '';
			fillWeb(editSession.web ?? null);
			credentialId = editSession.credential_id ?? '';
			name = editSession.name;
			host = editSession.host;
			portStr = String(editSession.port);
			hostLabel = editSession.host_label ?? '';
			addressRows = (editSession.alt_addresses ?? []).map((a) => ({ label: a.label ?? '', host: a.host, port: a.port ? String(a.port) : '', direct: !!a.direct, via: a.via_session_id ?? '', wireguard: a.via_wireguard ?? '' }));
			addressMode = editSession.connect_mode ?? 'auto';
			addressCheck = editSession.address_check == null ? '' : editSession.address_check ? 'on' : 'off';
			// A session that asks for each person's own login was read with
			// the reader's filled in; its own user name is the one to edit.
			username = editSession.credential?.personal_target ? (editSession.credential.own_username ?? editSession.username) : editSession.username;
			authType = editSession.auth_method.type === 'Password' && editSession.auth_method.password_ref ? 'Manager' : editSession.auth_method.type;
			password = editSession.auth_method.password ?? '';
			keyPath = editSession.auth_method.path ?? '';
			keyId = editSession.auth_method.key_id ?? '';
			keyPassphrase = editSession.auth_method.passphrase ?? '';
			passwordRef = editSession.auth_method.type === 'Password' ? (editSession.auth_method.password_ref ?? null) : null;
			keyPassphraseRef = editSession.auth_method.type === 'Key' ? (editSession.auth_method.passphrase_ref ?? null) : null;
			tryAgentKeys = editSession.try_agent_keys === true;
			shell = editSession.shell ?? '';
			sshOptions = editSession.ssh_options ?? {};
			tagsStr = editSession.tags.join(', ');
			folderIdStr = editSession.folder_id ?? '';
			notes = editSession.notes ?? '';
			wolMac = editSession.wol?.mac ?? '';
			wolBroadcast = editSession.wol?.broadcast ?? '';
			wolPort = editSession.wol?.port ? String(editSession.wol.port) : '';
			wolOpen = !!wolMac;
			customFields = (editSession.custom_fields ?? []).map((f) => ({ ...f, hidden: !!f.hidden, shown: false }));
			docsOpen = !!notes.trim() || customFields.length > 0;
			terminalTheme = editSession.terminal_theme ?? '';
			monitoringChoice = editSession.monitoring == null ? '' : editSession.monitoring ? 'on' : 'off';
			cursorChoice = editSession.cursor_style ?? '';
			blinkChoice = editSession.cursor_blink == null ? '' : editSession.cursor_blink ? 'on' : 'off';
			historyChoice = editSession.history ?? '';
			tmuxChoice = editSession.tmux?.mode === 'attach' || editSession.tmux?.mode === 'ask' || editSession.tmux?.mode === 'off' ? editSession.tmux.mode : '';
			tmuxMouse = !!editSession.tmux?.mouse;
			tmuxProgram = tmuxTool(editSession.tmux?.tool);
			x11Desktop = editSession.x11_desktop?.desktop ?? '';
			x11Command = editSession.x11_desktop?.command ?? '';
			termType = editSession.terminal?.term ?? '';
			backspaceChoice = editSession.terminal?.backspace === 'ctrlh' ? 'ctrlh' : '';
			encodingChoice = editSession.terminal?.encoding ?? '';
			tmuxName = editSession.tmux?.name ?? '';
			colorsOpen = false;
			if (editSession.jump_chain && editSession.jump_chain.length > 0) {
				jumpEnabled = true;
				jumpHops = editSession.jump_chain.map(j => ({
					host: j.host,
					port: String(j.port),
					// Each person's own: the hop's own user name is the one to edit.
					username: j.credential?.personal_target ? (j.credential.own_username ?? j.username) : j.username,
					authType: j.auth_method.type === 'Password' && j.auth_method.password_ref ? 'Manager' : j.auth_method.type,
					password: j.auth_method.type === 'Password' ? (j.auth_method.password ?? '') : '',
					keyPath: j.auth_method.type === 'Key' ? (j.auth_method.path ?? '') : '',
					keyPassphrase: j.auth_method.type === 'Key' ? (j.auth_method.passphrase ?? '') : '',
					passwordRef: j.auth_method.type === 'Password' ? (j.auth_method.password_ref ?? null) : null,
					keyPassphraseRef: j.auth_method.type === 'Key' ? (j.auth_method.passphrase_ref ?? null) : null,
					credentialId: j.credential_id ?? '',
					read: j,
				}));
			} else {
				jumpEnabled = false;
				jumpHops = [];
			}
		wireguardId = editSession.wireguard_id ?? '';
		if (editSession.proxy) {
			proxyEnabled = true;
			proxyType = (editSession.proxy.proxy_type as 'socks5' | 'socks4' | 'http') ?? 'socks5';
			proxyHost = editSession.proxy.host ?? '127.0.0.1';
			proxyPort = String(editSession.proxy.port ?? 9050);
			proxyUsername = editSession.proxy.username ?? '';
			proxyPassword = editSession.proxy.password ?? '';
			proxyPasswordRef = editSession.proxy.password_ref ?? null;
		} else {
			proxyEnabled = false;
			proxyPasswordRef = null;
		}
		} else {
			kind = 'ssh';
			filesProto = '';
			ftpTls = '';
			bmcVncPort = '';
			bmcVncPassword = '';
			bmcVncTls = false;
			domain = '';
			os = 'windows';
			sharePath = '';
			rdpClipboard = '';
			rdpClient = 'ironrdp';
			rdpForwardLockKeys = true;
			fillRdpOptions(null);
			viaSessionId = '';
			vncEncryption = '';
			telnetOptions = { ...DEFAULT_TELNET_OPTIONS };
			serialOptions = { ...DEFAULT_SERIAL_OPTIONS };
			spiceTlsPort = '';
			spiceCa = '';
			spiceSubject = '';
			credentialId = '';
			name = '';
			host = '';
			portStr = '22';
			hostLabel = '';
			addressRows = [];
			addressMode = 'auto';
			addressCheck = '';
			username = 'root';
			authType = 'Password';
			password = '';
			keyPath = '';
			keyId = '';
			keyPassphrase = '';
			passwordRef = null;
			keyPassphraseRef = null;
			tryAgentKeys = false;
			shell = '';
			sshOptions = {};
			tagsStr = '';
			folderIdStr = folderId ?? '';
			notes = '';
			wolMac = '';
			wolBroadcast = '';
			wolPort = '';
			wolOpen = false;
			customFields = [];
			docsOpen = false;
			terminalTheme = '';
			monitoringChoice = '';
			cursorChoice = '';
			blinkChoice = '';
			historyChoice = '';
			tmuxChoice = '';
			tmuxMouse = false;
			tmuxProgram = 'tmux';
			x11Desktop = '';
			x11Command = '';
			termType = '';
			backspaceChoice = '';
			encodingChoice = '';
			tmuxName = '';
			colorsOpen = false;
			jumpEnabled = false;
			jumpHops = [];
			wireguardId = '';
			proxyEnabled = false;
			proxyType = 'socks5';
			proxyHost = '127.0.0.1';
			proxyPort = '9050';
			proxyUsername = '';
			proxyPassword = '';
			wslDistro = '';
			proxyPasswordRef = null;
		}
		error = undefined;
	}

	async function handleSave(): Promise<void> {
		if (!canSave) return;
		// "Password manager" without a chosen entry would save a login with
		// no password at all.
		const ssh = kind === 'ssh';
		if (ssh && ((authType === 'Manager' && !passwordRef && !usedCredential && !personal) || (jumpEnabled && jumpHops.some((h) => h.authType === 'Manager' && !h.passwordRef && !hopCredential(h) && !hopPersonal(h))))) {
			error = t('session.manager_pick_entry');
			return;
		}
		if (wolMac.trim() && !parseMac(wolMac) && kind !== 'serial' && kind !== 'wsl') {
			error = t('net.bad_mac');
			wolOpen = true;
			return;
		}
		saving = true;
		error = undefined;

		// A whole address pasted into a web session's host field is split first.
		if (kind === 'web') splitWebAddress();
		const port = kind === 'wsl' || kind === 'serial' ? 0 : (parseInt(portStr, 10) || parseInt(DEFAULT_PORT[kind], 10) || 22);
		const rdp = kind === 'rdp';
		const vnc = kind === 'vnc';
		const spice = kind === 'spice';
		const wsl = kind === 'wsl';
		const telnet = kind === 'telnet';
		const serial = kind === 'serial';
		const winbox = kind === 'winbox';
		const web = kind === 'web';
		const ftp = kind === 'ftp';
		/** Jump hosts, proxies, login shells and ssh_config are SSH's alone. */
		const bmc = kind === 'bmc';
		const pve = kind === 'proxmox';
		const s3 = kind === 's3';
		const s3ToSave: S3Options | null = s3 ? s3OptionsToSave() : null;
		const mqtt = kind === 'mqtt';
		const desktop = rdp || vnc || spice || wsl || telnet || serial || winbox || web || ftp || bmc || pve || mqtt || s3;
		const proxmoxToSave = pve ? proxmoxOptionsToSave() : null;
		const mqttToSave = mqtt ? mqttOptionsToSave() : null;
		const filesToSave = kind === 'ssh' && filesProto ? filesProto : null;
		const ftpToSave: FtpOptions | null = ftp ? { tls: ftpTls || null } : null;
		const vncToSave: VncOptions | null = vnc && vncEncryption ? { encryption: vncEncryption } : null;
		const via = vnc || spice ? viaSessionId || null : null;
		const tlsPort = parseInt(spiceTlsPort, 10);
		const spiceToSave: SpiceOptions | null = spice
			? {
					tls_port: tlsPort > 0 && tlsPort < 65536 ? tlsPort : null,
					ca: spiceCa.trim() ? spiceCa.trim() + '\n' : null,
					host_subject: spiceSubject.trim() || null,
				}
			: null;
		/** WSL and VNC have no username to share; their login stays their own. */
		const credential = takesCredential ? credentialId || null : null;
		// RDP and VNC are password logons; the toggle below is SSH-only and
		// its value is ignored here rather than trusted. WSL signs in by
		// itself: nothing to keep, so a password left in the form is not saved.
		// Each person's own: nothing secret is kept with the shared session.
		const authMethod: AuthMethod = personal
			? { type: 'Agent' }
			: wsl || serial
			? { type: 'Password' }
			: desktop
			? passwordAuth(password, passwordRef)
			: authType === 'Password'
			? passwordAuth(password, null)
			: authType === 'Manager'
			? passwordAuth('', passwordRef)
			: authType === 'Key'
				? {
						type: 'Key',
						// One source or the other, never both: the picker clears
						// whichever the user did not choose.
						path: keyId ? undefined : keyPath.trim(),
						key_id: keyId || undefined,
						// A passphrase from a password manager wins; the typed one is
						// not kept beside it. An imported key carries its own.
						passphrase: keyPassphraseRef && !keyId ? undefined : keyPassphrase || undefined,
						passphrase_ref: keyId ? undefined : (keyPassphraseRef ?? undefined)
					}
				: { type: 'Agent' };
		const tags = tagsStr.split(',').map(t => t.trim()).filter(Boolean);
		const notesToSave = notes.trim() ? notes : null;
		// Remote desktops paint their own screen, and WinBox is its own
		// program: no terminal colours.
		const noTerminal = kind === 'rdp' || kind === 'vnc' || kind === 'spice' || winbox || ftp || s3 || bmc || pve || !!filesProto;
		const themeToSave = noTerminal ? null : terminalTheme || null;
		const cursorToSave = noTerminal ? null : cursorChoice || null;
		const blinkToSave = noTerminal || !blinkChoice ? null : blinkChoice === 'on';
		// Only SSH and WSL sessions have a server to monitor.
		const monitoringToSave = (termSsh || kind === 'wsl') && monitoringChoice ? monitoringChoice === 'on' : null;
		const historyToSave = noTerminal ? null : historyChoice || null;
		// tmux runs on an SSH server only. A name is kept only beside a choice
		// or a folder that turns it on.
		const x11ToSave = termSsh && x11Desktop ? { desktop: x11Desktop, command: x11Desktop === 'custom' ? x11Command.trim() : null } : null;
		const terminalToSave: TerminalOptions | null = termSsh && (termType.trim() || backspaceChoice || encodingChoice)
			? { term: termType.trim() || null, backspace: backspaceChoice || null, encoding: encodingChoice || null }
			: null;
		if (kind === 'rdp' && rdpRemoteApp && !rdpProgram.trim()) {
			error = t('session.rdp_app_program_missing');
			return;
		}
		if (terminalToSave?.term && !/^[\x21-\x7e]{1,64}$/.test(terminalToSave.term)) {
			error = t('session.term_type_invalid');
			return;
		}
		if (x11ToSave?.desktop === 'custom' && !x11ToSave.command) {
			error = t('x11desktop.command_needed');
			return;
		}
		const tmuxNameToSave = tmuxName.trim();
		if (tmuxKind && tmuxOn && tmuxNameToSave && !validTmuxName(tmuxNameToSave)) {
			error = t('tmux.name_invalid');
			saving = false;
			return;
		}
		const tmuxToSave: TmuxSetting | null =
			tmuxKind && (tmuxChoice || tmuxNameToSave || tmuxMouse || tmuxProgram !== 'tmux')
				? {
						// WSL has no picker: asking there means attach.
						mode: tmuxChoice === 'ask' && kind !== 'ssh' ? 'attach' : tmuxChoice || 'inherit',
						name: tmuxNameToSave || null,
						...(tmuxMouse ? { mouse: true } : {}),
						...(tmuxProgram !== 'tmux' ? { tool: tmuxProgram } : {})
					}
				: null;
		const fieldsToSave: CustomField[] = customFields
			.filter((f) => f.name.trim() || f.value.trim())
			.map((f) => (f.hidden ? { name: f.name.trim(), value: f.value, hidden: true } : { name: f.name.trim(), value: f.value }));

		const jumpChain: JumpHostConfig[] | null = jumpChainToSave(desktop, jumpEnabled, jumpHops.map(h => {
				const hopAuth: AuthMethod = h.authType === 'Password'
					? passwordAuth(h.password, null)
					: h.authType === 'Manager'
					? passwordAuth('', h.passwordRef)
					: h.authType === 'Key'
						? {
								type: 'Key',
								path: h.keyPath.trim(),
								passphrase: h.keyPassphraseRef ? undefined : h.keyPassphrase || undefined,
								passphrase_ref: h.keyPassphraseRef ?? undefined
							}
						: { type: 'Agent' };
				// As for the session's own login: a login a credential filled in
				// goes back as it came, so the backend keeps the hop's own.
				const filled = !!hopCredential(h) && !!h.read?.credential && !h.read.credential.missing;
				return {
					host: h.host.trim(),
					port: parseInt(h.port, 10) || 22,
					username: filled && h.read ? h.read.username : h.username.trim(),
					// Each person's own: nothing secret is kept with the shared session.
					auth_method: hopPersonal(h) ? { type: 'Agent' } : filled && h.read ? h.read.auth_method : hopAuth,
					credential_id: h.credentialId || null,
				};
			}));

		// The weakenings in force are stored with the session, those written
		// here included, so the session list can flag a weaker session.
		const mine = [...new Set([...(sshOptions.my_accepted_weakenings ?? []), ...(sshSection?.acceptedNow() ?? [])])];
		const finalOptions: SshOptions = { ...sshOptions, my_accepted_weakenings: mine };
		const hasOptions = !desktop && (!!finalOptions.imported || (finalOptions.lines ?? []).length > 0);
		const sshOptionsToSave = hasOptions ? finalOptions : null;

		const proxyConfig = !desktop && proxyEnabled ? {
			proxy_type: proxyType,
			host: proxyHost.trim(),
			port: parseInt(proxyPort, 10) || 9050,
			username: proxyUsername.trim() || null,
			password: proxyPasswordRef ? null : (proxyPassword || null),
			password_ref: proxyPasswordRef ?? undefined,
		} : null;

		const altToSave = addressesToSave();
		try {
			if (isEditing && editSession) {
				// A login a credential filled in goes back as it came, so the
				// backend knows it is not the session's own and keeps that.
				const filled = !!usedCredential && !!editSession.credential && !editSession.credential.missing;
				await sessionUpdate({
					...editSession,
					name: name.trim(),
					host: kind === 'wsl' ? (host.trim() || 'wsl') : host.trim(),
					port,
					username: filled ? editSession.username : username.trim(),
					auth_method: filled ? editSession.auth_method : authMethod,
					folder_id: folderIdStr || null,
					tags,
					jump_chain: jumpChain,
					proxy: proxyConfig,
					wireguard_id: wireguardToSave(),
					shell: desktop ? null : (shell.trim() || null),
					kind,
					domain: filled ? (editSession.domain ?? null) : rdp ? (domain.trim() || null) : null,
					// A session that changed protocol changed machine type too.
					// Picked by hand: kept. Automatic: what the last connect
					// found, unless cleared, switched from a picked one, or
					// the protocol changed (so did the machine type).
					detected_os: rdp ? os : osChoice ? osChoice : autoOs || (winbox ? 'mikrotik' : null),
					os_manual: !rdp && !!osChoice,
					share_path: rdp ? (sharePath.trim() || null) : null,
					rdp_clipboard: rdp && rdpClipboard ? rdpClipboard : null,
					rdp_use_freerdp: rdp && rdpClient === 'freerdp',
					rdp_forward_lock_keys: rdp ? rdpForwardLockKeys : null,
					rdp: rdp ? rdpOptionsToSave() : null,
					via_session_id: via,
					try_agent_keys: !desktop && authType === 'Key' && tryAgentKeys ? true : null,
					wsl_distro: kind === 'wsl' ? wslDistro.trim() : null,
					telnet: telnet ? { ...telnetOptions } : null,
					serial: serial ? { ...serialOptions } : null,
					web: web ? { ...webToSave(), certs: webCerts } : null,
					proxmox: proxmoxToSave,
					mqtt: mqttToSave ? { ...mqttToSave, certs: editSession.mqtt?.certs } : null,
					bmc: bmc ? { ...editSession.bmc, vnc: bmcVncToSave() } : null,
					files: filesToSave,
					ftp: ftpToSave,
					s3: s3ToSave,
					spice: spiceToSave,
					vnc: vncToSave,
					ssh_options: sshOptionsToSave,
					credential_id: credential,
					credential: null,
					notes: notesToSave,
					custom_fields: fieldsToSave.length ? fieldsToSave : null,
					terminal_theme: themeToSave,
					cursor_style: cursorToSave,
					cursor_blink: blinkToSave,
					monitoring: monitoringToSave,
					history: historyToSave,
					tmux: tmuxToSave,
					x11_desktop: x11ToSave,
					terminal: terminalToSave,
					host_label: altToSave ? (hostLabel.trim() || null) : null,
					alt_addresses: altToSave,
					connect_mode: altToSave ? addressMode : null,
					address_check: altToSave ? addressCheckToSave() : null,
					wol: wolToSave(),
				});
				// Its open tabs take the new colours (and monitoring choice) at once.
				setSessionTerminalTheme(editSession.id, themeToSave);
				setSessionMonitoring(editSession.id, monitoringToSave);
				setSessionCursor(editSession.id, cursorToSave, blinkToSave);
			} else {
				await sessionCreate({
					name: name.trim(),
					host: kind === 'wsl' ? (host.trim() || 'wsl') : host.trim(),
					port,
					username: username.trim(),
					authMethod: authMethod,
					folderId: folderIdStr || null,
					tags,
					vaultId: sessionVault,
					jumpChain,
					proxy: proxyConfig,
					wireguardId: wireguardToSave(),
					shell: desktop ? null : (shell.trim() || null),
					kind,
					domain: rdp ? domain : null,
					detectedOs: rdp ? os : (osChoice || autoOs || (winbox ? 'mikrotik' : null)),
					osManual: !rdp && !!osChoice,
					sharePath: rdp ? sharePath : null,
					rdpClipboard: rdp && rdpClipboard ? rdpClipboard : null,
					rdpUseFreerdp: rdp && rdpClient === 'freerdp',
					rdpForwardLockKeys: rdp ? rdpForwardLockKeys : null,
					rdp: rdp ? rdpOptionsToSave() : null,
					viaSessionId: via,
					tryAgentKeys: !desktop && authType === 'Key' && tryAgentKeys,
					sshOptions: sshOptionsToSave,
					wslDistro: kind === 'wsl' ? wslDistro.trim() : null,
					telnet: telnet ? { ...telnetOptions } : null,
					serial: serial ? { ...serialOptions } : null,
					web: web ? webToSave() : null,
					proxmox: proxmoxToSave,
					mqtt: mqttToSave,
					bmc: bmc ? { vnc: bmcVncToSave() } : null,
					files: filesToSave,
					ftp: ftpToSave,
					s3: s3ToSave,
					spice: spiceToSave,
					vnc: vncToSave,
					credentialId: credential,
					notes: notesToSave,
					customFields: fieldsToSave,
					terminalTheme: themeToSave,
					cursorStyle: cursorToSave,
					cursorBlink: blinkToSave,
					monitoring: monitoringToSave,
					history: historyToSave,
					tmux: tmuxToSave,
					x11Desktop: x11ToSave,
					terminal: terminalToSave,
					hostLabel: altToSave ? hostLabel : null,
					altAddresses: altToSave,
					connectMode: altToSave ? addressMode : null,
					wol: wolToSave(),
					addressCheck: altToSave ? addressCheckToSave() : null
				});
			}
			onsave?.();
			open = false;
		} catch (err) {
			error = String(err);
		} finally {
			saving = false;
		}
	}

	/** A password logon: the entry from a password manager, or the typed password. */
	function passwordAuth(typed: string, ref: SecretRef | null): AuthMethod {
		return ref ? { type: 'Password', password_ref: ref } : { type: 'Password', password: typed || undefined };
	}

	/**
	 * A user name from the picked entry, for a field still empty (or still the
	 * default a new session starts with). One the user typed is never replaced.
	 */
	function nameFromEntry(current: string, entry: EntrySummary): string {
		const picked = entry.username?.trim();
		if (!picked) return current;
		const untouched = current.trim() === '' || (!isEditing && current === 'root');
		return untouched ? picked : current;
	}

	async function browseKey(setter: (path: string) => void): Promise<void> {
		try {
			const selected = await openDialog({
				multiple: false,
				directory: false,
				title: t('session.select_key_file'),
				filters: [
					{ name: t('session.ssh_private_key_filter'), extensions: ['pem', 'key', 'ppk', 'rsa', 'ed25519', 'ecdsa', 'dsa'] },
					{ name: 'All Files', extensions: ['*'] },
				],
			});
			if (typeof selected === 'string') setter(selected);
		} catch {
			// User cancelled the dialog
		}
	}

	async function browseFolder(): Promise<void> {
		try {
			const selected = await openDialog({ multiple: false, directory: true, title: t('session.rdp_share_folder') });
			if (typeof selected === 'string') sharePath = selected;
		} catch {
			// User cancelled the dialog
		}
	}

	/** The gateway settings as saved; all null without a gateway. */
	function gatewayToSave(): Pick<RdpOptions, 'gateway' | 'gateway_detect' | 'gateway_rpc' | 'gateway_user' | 'gateway_password'> {
		const gateway = rdpGateway.trim();
		const own = !!gateway && rdpGatewayOwnLogin && !!rdpGatewayUser.trim();
		return {
			gateway: gateway || null,
			gateway_detect: gateway && rdpGatewayDetect ? true : null,
			gateway_rpc: gateway && rdpGatewayRpc ? true : null,
			gateway_user: own ? rdpGatewayUser.trim() : null,
			gateway_password: own && rdpGatewayPassword ? rdpGatewayPassword : null,
		};
	}

	/** Another shared folder, picked in the folder dialog. */
	async function addDrive(): Promise<void> {
		try {
			const selected = await openDialog({ multiple: false, directory: true, title: t('session.rdp_share_folder') });
			if (typeof selected === 'string' && !rdpDrives.includes(selected)) rdpDrives = [...rdpDrives, selected];
		} catch {
			// User cancelled the dialog
		}
	}

	function addHop(): void {
		jumpHops = [...jumpHops, { host: '', port: '22', username: 'root', authType: 'Password', password: '', keyPath: '', keyPassphrase: '', passwordRef: null, keyPassphraseRef: null, credentialId: '', read: null }];
	}

	function addField(): void {
		customFields = [...customFields, { name: '', value: '', hidden: false, shown: true }];
	}

	function removeField(index: number): void {
		customFields = customFields.filter((_, i) => i !== index);
	}

	function removeHop(index: number): void {
		jumpHops = jumpHops.filter((_, i) => i !== index);
	}

	function handleClose(): void {
		if (!saving) {
			open = false;
		}
	}
</script>

<svelte:window bind:innerWidth={windowWidth} />

<Modal {open} onclose={handleClose} title={isEditing ? t('session.edit_session') : cloneSession ? t('session.clone_session') : t('session.new')} maxWidth={wide ? WIDE_DIALOG : undefined} height={isMobile() ? undefined : DIALOG_HEIGHT} fullOnPhone>
	<!-- Not a form while a DevOps editor (with a form of its own) is shown. -->
	<svelte:element this={devopsPicked ? 'div' : 'form'} class="form session-form" onsubmit={(e: SubmitEvent) => { e.preventDefault(); if (!devopsPicked) handleSave(); }}>
		<!-- Same control as the auth method below, but a grid that wraps into
		     rows where the window is narrow, so no protocol is cut to "S…". -->
		<div class="auth-section">
			<span class="auth-label">{t('session.protocol')}</span>
			<!-- First the kind of session, then the protocols of that kind. -->
			<div class="category-tabs" role="tablist" aria-label={t('session.protocol')}>
				{#each visibleGroups as g (g.id)}
					<button type="button" role="tab" class="category-tab" class:active={!devopsPicked && g.id === group} aria-selected={!devopsPicked && g.id === group} disabled={saving} onclick={() => pickGroup(g.id)}>
						{t(`session.category_${g.id}`)}
					</button>
				{/each}
				{#if showExtraTabs}
					<button type="button" role="tab" class="category-tab" class:active={extraTab === 'databases'} aria-selected={extraTab === 'databases'} disabled={saving} onclick={() => (extraTab = 'databases')}>
						{t('nav.databases')}
					</button>
					<button type="button" role="tab" class="category-tab" class:active={extraTab === 'devops'} aria-selected={extraTab === 'devops'} disabled={saving} onclick={() => (extraTab = 'devops')}>
						{t('devops.sessions_group')}
					</button>
				{/if}
			</div>
			{#if extraTab === 'devops'}
			<div class="auth-toggle protocol-toggle">
				{#each devopsTools as tool (tool.id)}
					<button type="button" class="auth-btn" class:active={shownDevopsTool === tool.id} onclick={() => (devopsTool = tool.id)}>
						{tool.label()}
					</button>
				{/each}
			</div>
			{:else if !extraTab}
			<div class="auth-toggle protocol-toggle">
				{#each groupKinds as k (k)}
					<button type="button" class="auth-btn" class:active={proto === k} disabled={saving} onclick={() => setKind(k)} title={k === 'rdp' ? t('session.protocol_rdp') : undefined}>
						{k === 'rdp' ? t('session.protocol_rdp_short') : t(`session.protocol_${k}`)}
					</button>
				{/each}
			</div>
			{/if}
		</div>

		{#if extraTab === 'databases'}
			<ConnectionEditor inline open onclose={() => {}} onsaved={connectionAdded} />
		{:else if extraTab === 'devops'}
			{#key shownDevopsTool}
				{#if shownDevopsTool === 'kubernetes'}
					<ClusterEditor inline open initial={null} onclose={() => {}} onsaved={clusterAdded} ondeleted={() => {}} />
				{:else if shownDevopsTool === 'containers'}
					<HostEditor inline open host={null} onclose={() => {}} onsaved={hostAdded} ondeleted={() => {}} />
				{:else if shownDevopsTool === 'ansible'}
					<AnsibleProjectEditor inline open onclose={() => {}} oncreate={(p) => projectAdded('ansible', p.id)} />
				{:else if shownDevopsTool === 'tofu'}
					<TofuProjectEditor inline open onclose={() => {}} oncreate={(p) => projectAdded('tofu', p.id)} />
				{/if}
			{/key}
		{:else}

		<!-- On a wide window two columns; otherwise the columns vanish
		     (display: contents) and it is one list as before. -->
		<div class="columns" class:wide>
		<div class="column">
		{#if wide}<span class="column-title">{t('session.column_connection')}</span>{/if}
		<Input label={t('session.name')} bind:value={name} placeholder={kind === 'rdp' ? 'Office PC' : kind === 'telnet' ? 'Core switch' : kind === 'serial' ? 'Switch console' : kind === 'winbox' ? 'Router' : kind === 'web' ? 'iDRAC rack 3' : kind === 'bmc' ? 'iLO rack 2' : kind === 'proxmox' ? 'pve1' : kind === 'mqtt' ? 'Home broker' : proto === 'ftp' || filesProto ? 'File server' : 'My Server'} disabled={saving} />

		{#if kind === 'wsl'}
			<div class="shell-field">
				<label class="via-label" for="wsl-distro">{t('session.wsl_distro')}</label>
				{#if availableDistros.length > 0}
					<select id="wsl-distro" class="via-select" bind:value={wslDistro} disabled={saving}>
						{#each availableDistros as d}
							<option value={d}>{d}</option>
						{/each}
					</select>
				{:else}
					<Input
						label={t('session.wsl_distro')}
						bind:value={wslDistro}
						placeholder={t('session.wsl_distro_placeholder')}
						disabled={saving}
					/>
				{/if}
			</div>
		{:else if kind === 'serial'}
			<div class="shell-field">
				<label class="via-label" for="serial-port">{t('serial.port')}</label>
				<div class="key-path-row">
					<div class="key-path-input">
						{#if serialPortTyped}
							<Input bind:value={host} placeholder={isWindows() ? 'COM3' : '/dev/ttyUSB0'} disabled={saving} />
						{:else}
							<select id="serial-port" class="via-select" bind:value={host} disabled={saving}>
								{#each serialPorts as p (p.name)}
									<option value={p.name}>{p.description ? `${p.name} · ${p.description}` : p.name}</option>
								{/each}
							</select>
						{/if}
					</div>
					<Button variant="secondary" size="sm" onclick={loadSerialPorts} disabled={saving || serialPortsLoading}>
						{t('serial.refresh')}
					</Button>
				</div>
				<p class="shell-hint">
					{#if serialPorts.length === 0 && !serialPortsLoading}
						{t('serial.no_ports')}
					{/if}
					{#if serialPorts.length > 0}
						<button type="button" class="link-btn" onclick={() => (serialPortTyped = !serialPortTyped)} disabled={saving}>
							{serialPortTyped ? t('serial.pick_port') : t('serial.type_port')}
						</button>
					{/if}
				</p>
			</div>
		{:else}
			<div class="row">
				<div class="field-host">
					<Input label={kind === 'web' ? t('web.address') : t('session.host')} bind:value={host} placeholder={kind === 'web' ? 'https://192.168.1.10:8006' : '192.168.1.1'} disabled={saving} />
				</div>
				<div class="field-port">
					<Input label={t('session.port')} bind:value={portStr} type="number" placeholder={DEFAULT_PORT[kind]} disabled={saving} />
				</div>
			</div>
			{#if kind === 'ssh'}
				<SessionAddresses bind:mainLabel={hostLabel} bind:rows={addressRows} bind:mode={addressMode} bind:check={addressCheck} checkByDefault={getSettings().checkAddresses} jumpSessions={sshSessions.filter((s) => s.id !== editSession?.id).map((s) => ({ id: s.id, name: s.name }))} wireguardProfiles={wgProfiles} routed={jumpEnabled || proxyEnabled} port={portStr} disabled={saving} />
			{/if}
			{#if wireguardKinds.includes(kind) && (wgProfiles.length || wireguardId)}
				<div class="shell-field">
					<label class="via-label" for="session-wireguard">{t('wireguard.session_route')}</label>
					<select id="session-wireguard" class="via-select" bind:value={wireguardId} disabled={saving}>
						<option value="">{t('wireguard.none')}</option>
						{#each wgProfiles as wg (wg.id)}
							<option value={wg.id}>{wg.name}</option>
						{/each}
						{#if wireguardId && !wgProfiles.some((wg) => wg.id === wireguardId)}
							<option value={wireguardId}>{t('wireguard.missing')}</option>
						{/if}
					</select>
					<p class="shell-hint">{jumpEnabled ? t('wireguard.session_route_jump_hint') : t('wireguard.session_route_hint')}</p>
				</div>
			{/if}
		{/if}

		<!-- The passwords this session used before (editing only: a new or
		     cloned session has none). Use puts one back as the typed password. -->
		{#snippet pastPasswords()}
			{#if editSession && !passwordRef}
				<PasswordHistory owner={{ session: editSession.id }} disabled={saving} onrestore={(p) => { password = p; passwordRef = null; if (authType === 'Manager') authType = 'Password'; }} />
			{/if}
		{/snippet}

		{#if takesCredential}
			<div class="shell-field">
				<label class="via-label" for="session-login">{t('credential.login')}</label>
				<select id="session-login" class="via-select" value={credentialId} onchange={(e) => pickCredential(e.currentTarget.value)} disabled={saving}>
					{#if folderCredential}
						<option value="">{personalFromFolder ? t('credential.from_folder_personal', { folder: folderCredential.folder.name }) : folderCredential.credential ? t('credential.from_folder', { name: folderCredential.credential.name, folder: folderCredential.folder.name }) : t('credential.from_folder_missing', { folder: folderCredential.folder.name })}</option>
						<option value={OWN_LOGIN}>{t('credential.own_login')}</option>
					{:else}
						<option value="">{t('credential.own_login')}</option>
					{/if}
					{#if sessionVault !== null || credentialId === PERSONAL_LOGIN}
						<option value={PERSONAL_LOGIN}>{t('credential.personal_login')}</option>
					{/if}
					{#each credentialGroups as g (g.label ?? '')}
						{#if g.label === null}
							{#each g.credentials as c (c.id)}
								<option value={c.id}>{c.name} ({c.username})</option>
							{/each}
						{:else}
							<optgroup label={g.label}>
								{#each g.credentials as c (c.id)}
									<option value={c.id}>{c.name} ({c.username})</option>
								{/each}
							</optgroup>
						{/if}
					{/each}
					{#if credentialId && credentialId !== OWN_LOGIN && credentialId !== PERSONAL_LOGIN && !credentials.some((c) => c.id === credentialId)}
						<option value={credentialId}>{t('credential.missing')}</option>
					{/if}
				</select>
				{#if personal}
					<p class="shell-hint">{t('credential.personal_hint')}</p>
					<p class="shell-hint">{myPersonal ? t('credential.personal_yours', { name: myPersonal }) : t('credential.personal_yours_none')}</p>
				{:else if usedCredential}
					<p class="shell-hint">{t('credential.login_hint', { username: usedCredential.username })}</p>
				{:else if credentialId && credentialId !== OWN_LOGIN}
					<p class="shell-hint">{t('credential.missing_hint')}</p>
				{/if}
			</div>
		{/if}

		{#if kind !== 'vnc' && kind !== 'spice' && kind !== 'wsl' && kind !== 'serial' && !usedCredential}
			<Input label={personal ? t('credential.personal_username') : kind === 's3' ? t('s3.access_key') : kind === 'telnet' ? t('session.telnet_username') : kind === 'mqtt' ? t('session.username_optional') : t('session.username')} bind:value={username} placeholder={kind === 'rdp' ? 'Administrator' : kind === 's3' ? 'AKIAIOSFODNN7EXAMPLE' : kind === 'ftp' || kind === 'mqtt' ? 'anonymous' : kind === 'telnet' || kind === 'winbox' || kind === 'web' ? 'admin' : kind === 'bmc' ? 'root / Administrator' : 'root'} disabled={saving} />
		{/if}

		{#if kind === 'rdp'}
			{#if !isMobile()}
				<div class="shell-field">
					<label class="via-label" for="rdp-client">{t('session.rdp_client')}</label>
					<select id="rdp-client" class="via-select" bind:value={rdpClient} disabled={saving}>
						<option value="ironrdp">{t('session.rdp_client_ironrdp')}</option>
						<option value="freerdp">{t('session.rdp_client_freerdp')}</option>
					</select>
					{#if rdpClient === 'freerdp'}<p class="shell-hint">{t('session.rdp_client_freerdp_hint')}</p>{/if}
				</div>
			{/if}
			{#if !usedCredential && !personal}
			<div class="shell-field">
				<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
				{@render pastPasswords()}
				<p class="shell-hint">{t('session.rdp_password_hint')}</p>
			</div>
			<Input label={t('session.rdp_domain')} bind:value={domain} placeholder="CORP" disabled={saving} />
			{/if}
			<div class="shell-field">
				<label class="via-label" for="rdp-auth">{t('session.rdp_auth')}</label>
				<select id="rdp-auth" class="via-select" bind:value={rdpAuth} disabled={saving}>
					<option value="">{t('session.rdp_auth_ntlm')}</option>
					<option value="kerberos">{t('session.rdp_auth_kerberos')}</option>
				</select>
				{#if rdpAuth === 'kerberos'}
					<p class="shell-hint">{t('session.rdp_auth_kerberos_hint')}</p>
					<Input label={t('session.rdp_kdc')} bind:value={rdpKdc} placeholder="dc01.example.com" disabled={saving} />
					<p class="shell-hint">{t('session.rdp_kdc_hint')}</p>
				{/if}
			</div>
			<div class="shell-field">
				<Input label={t('session.rdp_gateway')} bind:value={rdpGateway} placeholder="gateway.example.com" disabled={saving} />
				<p class="shell-hint">{t('session.rdp_gateway_hint')}</p>
				{#if rdpGateway.trim()}
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={rdpGatewayDetect} disabled={saving} />
						<span class="jump-toggle-text">{t('session.rdp_gateway_detect')}</span>
					</label>
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={rdpGatewayRpc} disabled={saving} />
						<span class="jump-toggle-text">{t('session.rdp_gateway_rpc')}</span>
					</label>
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={rdpGatewayOwnLogin} disabled={saving} />
						<span class="jump-toggle-text">{t('session.rdp_gateway_own_login')}</span>
					</label>
					{#if rdpGatewayOwnLogin}
						<Input label={t('session.rdp_gateway_user')} bind:value={rdpGatewayUser} placeholder="CORP\user" disabled={saving} />
						<Input type="password" label={t('session.rdp_gateway_password')} bind:value={rdpGatewayPassword} placeholder={t('session.stored_encrypted')} disabled={saving} />
					{:else}
						<p class="shell-hint">{t('session.rdp_gateway_same_login')}</p>
					{/if}
				{/if}
			</div>
			<div class="auth-section">
				<span class="auth-label">{t('session.os')}</span>
				<div class="auth-toggle">
					<button type="button" class="auth-btn" class:active={os === 'windows'} disabled={saving} onclick={() => (os = 'windows')}>{t('session.os_windows')}</button>
					<button type="button" class="auth-btn" class:active={os === 'linux'} disabled={saving} onclick={() => (os = 'linux')}>{t('session.os_linux')}</button>
					<button type="button" class="auth-btn" class:active={os === 'gnome'} disabled={saving} onclick={() => (os = 'gnome')}>{t('session.os_gnome')}</button>
				</div>
			</div>
			<div class="auth-section">
				<span class="auth-label">{t('session.rdp_opens')}</span>
				<div class="auth-toggle">
					<button type="button" class="auth-btn" class:active={!rdpRemoteApp} disabled={saving} onclick={() => (rdpRemoteApp = false)}>{t('session.rdp_opens_desktop')}</button>
					<button type="button" class="auth-btn" class:active={rdpRemoteApp} disabled={saving} onclick={() => (rdpRemoteApp = true)}>RemoteApp</button>
				</div>
			</div>
			{#if rdpRemoteApp}
				<div class="shell-field">
					<Input label={t('session.rdp_app_program')} bind:value={rdpProgram} placeholder="C:\Windows\System32\notepad.exe" disabled={saving} />
					<p class="shell-hint">{t('session.rdp_remote_app_hint')}</p>
				</div>
				<Input label={t('session.rdp_app_args')} bind:value={rdpAppArgs} placeholder="C:\Users\Public\notes.txt" disabled={saving} />
				<Input label={t('session.rdp_program_dir')} bind:value={rdpWorkDir} placeholder="C:\Users\Public" disabled={saving} />
				{#if rdpClient === 'ironrdp' && !isMobile()}
					<div class="shell-field">
						<label class="via-label" for="rdp-app-windows">{t('session.rdp_app_windows')}</label>
						<select id="rdp-app-windows" class="via-select" bind:value={rdpAppWindows} disabled={saving}>
							<option value="">{t('session.rdp_app_windows_tab')}</option>
							<option value="separate">{t('session.rdp_app_windows_separate')}</option>
						</select>
						{#if rdpAppWindows === 'separate'}<p class="shell-hint">{t('session.rdp_app_windows_separate_hint')}</p>{/if}
					</div>
				{/if}
			{/if}
			{#if onIos}
			<div class="shell-field">
				<label class="jump-toggle">
					<input type="checkbox" checked={sharePath === APP_FILES_SHARE} disabled={saving} onchange={(e) => (sharePath = e.currentTarget.checked ? APP_FILES_SHARE : '')} />
					<span class="jump-toggle-text">{t('session.rdp_share_app_files')}</span>
				</label>
				<p class="shell-hint">{t('session.rdp_share_app_files_hint')}</p>
			</div>
			{:else}
			<div class="shell-field">
				<div class="key-path-row">
					<div class="key-path-input">
						<Input label={t('session.rdp_share_folder')} bind:value={sharePath} placeholder="C:\Users\me\Documents" disabled={saving} />
					</div>
					<Button variant="secondary" size="sm" onclick={browseFolder} disabled={saving}>
						{t('session.rdp_share_browse')}
					</Button>
				</div>
				<p class="shell-hint">{t('session.rdp_share_hint')}</p>
			</div>
			{/if}
			{#if !isMobile()}
			<div class="shell-field">
				{#each rdpDrives as _, i (i)}
					<div class="key-path-row">
						<div class="key-path-input">
							<Input label={t('session.rdp_share_more', { n: String(i + 2) })} bind:value={rdpDrives[i]} disabled={saving} />
						</div>
						<Button variant="secondary" size="sm" onclick={() => (rdpDrives = rdpDrives.filter((_, j) => j !== i))} disabled={saving}>
							{t('session.rdp_share_remove')}
						</Button>
					</div>
				{/each}
				{#if rdpDrives.length < 16}
					<div>
						<Button variant="secondary" size="sm" onclick={addDrive} disabled={saving}>{t('session.rdp_share_add')}</Button>
					</div>
				{/if}
				<label class="jump-toggle">
					<input type="checkbox" bind:checked={rdpAllDrives} disabled={saving} />
					<span class="jump-toggle-text">{t('session.rdp_share_all_drives')}</span>
				</label>
				<p class="shell-hint">{t('session.rdp_share_all_drives_hint')}</p>
			</div>
			{/if}
			{#if !isMobile()}
			<div class="shell-field">
				<Input label={t('session.rdp_files_port')} bind:value={rdpSftpPort} placeholder="22" disabled={saving} />
				<p class="shell-hint">{t('session.rdp_files_port_hint')}</p>
			</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="rdp-clipboard">{t('session.rdp_clipboard')}</label>
				<select id="rdp-clipboard" class="via-select" bind:value={rdpClipboard} disabled={saving}>
					<option value="">{t('session.rdp_clipboard_all')}</option>
					<option value="text">{t('session.rdp_clipboard_text')}</option>
					<option value="off">{t('session.rdp_clipboard_off')}</option>
				</select>
				<p class="shell-hint">{t('session.rdp_clipboard_hint')}</p>
			</div>
			{#if rdpClient === 'ironrdp' || isMobile()}
				<div class="shell-field">
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={rdpForwardLockKeys} disabled={saving} aria-describedby="rdp-forward-lock-keys-hint" />
						<span class="jump-toggle-text">{t('session.rdp_forward_lock_keys')}</span>
					</label>
					<p id="rdp-forward-lock-keys-hint" class="shell-hint">{t('session.rdp_forward_lock_keys_hint')}</p>
				</div>
			{/if}
			<details class="rdp-more">
				<summary>{t('session.rdp_more')}</summary>
				<div class="rdp-more-body">
					<div class="shell-field">
						<label class="via-label" for="rdp-resolution">{t('session.rdp_resolution')}</label>
						<select id="rdp-resolution" class="via-select" bind:value={rdpResolution} disabled={saving}>
							<option value="">{t('session.rdp_resolution_fit')}</option>
							{#each rdpResolutionChoices as r (r)}<option value={r}>{r.replace('x', ' × ')}</option>{/each}
						</select>
						{#if rdpResolution}<p class="shell-hint">{t('session.rdp_resolution_hint')}</p>{/if}
					</div>
					<div class="shell-field">
						<label class="via-label" for="rdp-scale">{t('session.rdp_scale')}</label>
						<select id="rdp-scale" class="via-select" bind:value={rdpScale} disabled={saving}>
							<option value="">{t('session.rdp_scale_auto')}</option>
							{#each rdpScaleChoices as v (v)}<option value={v}>{v} %</option>{/each}
						</select>
					</div>
					<div class="shell-field">
						<label class="via-label" for="rdp-colors">{t('session.rdp_colors')}</label>
						<select id="rdp-colors" class="via-select" bind:value={rdpColors} disabled={saving}>
							<option value="">{t('session.rdp_colors_32')}</option>
							<option value="16">{t('session.rdp_colors_16')}</option>
						</select>
					</div>
					<div class="shell-field">
						<label class="via-label" for="rdp-keyboard">{t('session.rdp_keyboard')}</label>
						<select id="rdp-keyboard" class="via-select" bind:value={rdpKeyboard} disabled={saving}>
							<option value="">{t('session.rdp_keyboard_default')}</option>
							{#if rdpKeyboard && !RDP_KEYBOARDS.some(([id]) => id === rdpKeyboard)}<option value={rdpKeyboard}>0x{rdpKeyboard}</option>{/if}
							{#each RDP_KEYBOARDS as [id, label] (id)}<option value={id}>{label}</option>{/each}
						</select>
						<p class="shell-hint">{t('session.rdp_keyboard_hint')}</p>
					</div>
					{#if !isMobile()}
						<div class="shell-field">
							<label class="via-label" for="rdp-sound">{t('session.rdp_sound')}</label>
							<select id="rdp-sound" class="via-select" bind:value={rdpSound} disabled={saving}>
								<option value="">{t('session.rdp_sound_here')}</option>
								<option value="off">{t('session.rdp_sound_off')}</option>
							</select>
						</div>
						{#if rdpSound !== 'off' && rdpClient === 'ironrdp'}
							<div class="shell-field">
								<label class="via-label" for="rdp-audio-quality">{t('session.rdp_audio_quality')}</label>
								<select id="rdp-audio-quality" class="via-select" bind:value={rdpAudioQuality} disabled={saving}>
									<option value="">{t('session.rdp_audio_high')}</option>
									<option value="medium">{t('session.rdp_audio_medium')}</option>
									<option value="dynamic">{t('session.rdp_audio_dynamic')}</option>
								</select>
							</div>
						{/if}
					{/if}
					<div class="shell-field">
						<label class="via-label" for="rdp-performance">{t('session.rdp_performance')}</label>
						<select id="rdp-performance" class="via-select" bind:value={rdpPerformance} disabled={saving}>
							<option value="">{t('session.rdp_performance_default')}</option>
							<option value="fast">{t('session.rdp_performance_fast')}</option>
							<option value="best">{t('session.rdp_performance_best')}</option>
						</select>
					</div>
					{#if rdpClient === 'ironrdp' || isMobile()}
						<div class="shell-field">
							<label class="via-label" for="rdp-keepalive">{t('session.rdp_keepalive')}</label>
							<select id="rdp-keepalive" class="via-select" bind:value={rdpKeepalive} disabled={saving}>
								<option value="">{t('session.rdp_interval_off')}</option>
								{#each RDP_INTERVALS as v (v)}<option value={v}>{rdpIntervalLabel(v)}</option>{/each}
							</select>
							<p class="shell-hint">{t('session.rdp_keepalive_hint')}</p>
						</div>
						<div class="shell-field">
							<label class="via-label" for="rdp-jiggler">{t('session.rdp_jiggler')}</label>
							<select id="rdp-jiggler" class="via-select" bind:value={rdpJiggler} disabled={saving}>
								<option value="">{t('session.rdp_interval_off')}</option>
								{#each RDP_INTERVALS as v (v)}<option value={v}>{rdpIntervalLabel(v)}</option>{/each}
							</select>
							<p class="shell-hint">{t('session.rdp_jiggler_hint')}</p>
						</div>
					{/if}
					<div class="shell-field">
						<label class="jump-toggle">
							<input type="checkbox" bind:checked={rdpCompression} disabled={saving} />
							<span class="jump-toggle-text">{t('session.rdp_compression')}</span>
						</label>
					</div>
					<div class="shell-field">
						<label class="jump-toggle">
							<input type="checkbox" bind:checked={rdpAdmin} disabled={saving} />
							<span class="jump-toggle-text">{t('session.rdp_admin')}</span>
						</label>
					</div>
					{#if !rdpRemoteApp}
						<div class="shell-field">
							<Input label={t('session.rdp_program')} bind:value={rdpProgram} placeholder="C:\Windows\System32\notepad.exe" disabled={saving} />
							<p class="shell-hint">{t('session.rdp_program_hint')}</p>
						</div>
						{#if rdpProgram.trim()}
							<Input label={t('session.rdp_program_dir')} bind:value={rdpWorkDir} placeholder="C:\Users\Public" disabled={saving} />
						{/if}
					{/if}
				</div>
			</details>
		{:else if kind === 'vnc'}
			<div class="shell-field">
				<label class="via-label" for="vnc-encryption">{t('session.vnc_encryption')}</label>
				<select id="vnc-encryption" class="via-select" bind:value={vncEncryption} disabled={saving}>
					<option value="">{t('session.vnc_encryption_none')}</option>
					<option value="vencrypt">{t('session.vnc_encryption_vencrypt')}</option>
					<option value="tls">{t('session.vnc_encryption_tls')}</option>
				</select>
				<p class="shell-hint">{vncEncryption ? t('session.vnc_encryption_hint') : t('session.vnc_encryption_none_hint')}</p>
			</div>
			<div class="shell-field">
				{#if vncEncryption === 'vencrypt'}
					<Input label={t('session.vnc_vencrypt_username')} bind:value={username} disabled={saving} />
					<p class="shell-hint">{t('session.vnc_vencrypt_username_hint')}</p>
				{:else}
					<Input label={t('session.vnc_mac_username')} bind:value={username} placeholder={t('session.vnc_mac_username_placeholder')} disabled={saving} />
					<p class="shell-hint">{t('session.vnc_mac_username_hint')}</p>
				{/if}
			</div>
			<div class="shell-field">
				<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} />
				{@render pastPasswords()}
				<p class="shell-hint">{username.trim() ? (vncEncryption === 'vencrypt' ? t('session.vnc_vencrypt_password_hint') : t('session.vnc_mac_password_hint')) : t('session.vnc_password_hint')}</p>
			</div>
			<div class="shell-field">
				<label class="via-label" for="vnc-via">{t('session.vnc_via')}</label>
				<select id="vnc-via" class="via-select" bind:value={viaSessionId} disabled={saving}>
					<option value="">{t('session.vnc_via_none')}</option>
					{#each sshSessions as s (s.id)}
						<option value={s.id}>{s.name} ({s.username}@{s.host})</option>
					{/each}
				</select>
				<p class="shell-hint">{t('session.vnc_via_hint')}</p>
			</div>
		{:else if kind === 'spice'}
			<div class="shell-field">
				<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} />
				{@render pastPasswords()}
				<p class="shell-hint">{t('spice.password_hint')}</p>
			</div>
			<div class="shell-field">
				<Input label={t('spice.tls_port')} bind:value={spiceTlsPort} type="number" placeholder={t('spice.tls_port_placeholder')} disabled={saving} />
				<p class="shell-hint">{t('spice.tls_port_hint')}</p>
			</div>
			{#if spiceTlsPort.trim()}
				<div class="shell-field">
					<label class="via-label" for="spice-ca">{t('spice.ca')}</label>
					<textarea id="spice-ca" class="spice-ca" rows="4" bind:value={spiceCa} placeholder="-----BEGIN CERTIFICATE-----" spellcheck="false" disabled={saving}></textarea>
					<p class="shell-hint">{t('spice.ca_hint')}</p>
				</div>
				<div class="shell-field">
					<Input label={t('spice.host_subject')} bind:value={spiceSubject} placeholder="O=Example,CN=host.example.com" disabled={saving} />
					<p class="shell-hint">{t('spice.host_subject_hint')}</p>
				</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="spice-via">{t('session.vnc_via')}</label>
				<select id="spice-via" class="via-select" bind:value={viaSessionId} disabled={saving}>
					<option value="">{t('session.vnc_via_none')}</option>
					{#each sshSessions as s (s.id)}
						<option value={s.id}>{s.name} ({s.username}@{s.host})</option>
					{/each}
				</select>
				<p class="shell-hint">{t('spice.via_hint')}</p>
			</div>
		{:else if kind === 'telnet'}
			<!-- Telnet has no login of its own: what is saved here is typed in
			     when the device prompts for it. No keys, jump hosts or proxies. -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
					<p class="shell-hint">{t('session.telnet_login_hint')}</p>
				</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="telnet-mode">{t('session.telnet_mode')}</label>
				<select id="telnet-mode" class="via-select" bind:value={telnetOptions.mode} disabled={saving}>
					<option value="active">{t('session.telnet_mode_active')}</option>
					<option value="passive">{t('session.telnet_mode_passive')}</option>
					<option value="raw">{t('session.telnet_mode_raw')}</option>
				</select>
				<p class="shell-hint">{t('session.telnet_mode_hint')}</p>
			</div>
			<div class="row">
				<div class="shell-field telnet-half">
					<label class="via-label" for="telnet-newline">{t('session.telnet_enter')}</label>
					<select id="telnet-newline" class="via-select" bind:value={telnetOptions.newline} disabled={saving}>
						<option value="crlf">CR LF</option>
						<option value="cr">CR</option>
						<option value="lf">LF</option>
					</select>
				</div>
				<div class="shell-field telnet-half">
					<label class="via-label" for="telnet-backspace">{t('session.telnet_backspace')}</label>
					<select id="telnet-backspace" class="via-select" bind:value={telnetOptions.backspace} disabled={saving}>
						<option value="del">DEL (^?)</option>
						<option value="ctrlh">Ctrl+H (^H)</option>
					</select>
				</div>
			</div>
			<p class="shell-hint">{t('session.telnet_keys_hint')}</p>
		{:else if kind === 'web'}
			<!-- The page runs in a window of its own that cannot reach the app;
			     the login is typed into it from the backend. See src-tauri/src/web. -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
				</div>
			{/if}
			<div class="row">
				<div class="shell-field telnet-half">
					<label class="via-label" for="web-scheme">{t('web.scheme')}</label>
					<select id="web-scheme" class="via-select" bind:value={webScheme} disabled={saving} onchange={() => { if (portStr === '443' || portStr === '80' || !portStr.trim()) portStr = webScheme === 'http' ? '80' : '443'; }}>
						<option value="https">HTTPS</option>
						<option value="http">HTTP</option>
					</select>
				</div>
				<div class="shell-field telnet-half">
					<Input label={t('web.path')} bind:value={webPath} placeholder="/" disabled={saving} />
				</div>
			</div>
			<div class="shell-field">
				<label class="via-label" for="web-login">{t('web.login')}</label>
				<select id="web-login" class="via-select" bind:value={webLogin} disabled={saving}>
					<option value="auto">{t('web.login_auto')}</option>
					<option value="idrac">Dell iDRAC</option>
					<option value="ilo">HPE iLO</option>
					<option value="proxmox">Proxmox VE / PBS</option>
					<option value="unifi">UniFi</option>
					<option value="generic">{t('web.login_generic')}</option>
					<option value="custom">{t('web.login_custom')}</option>
					<option value="off">{t('web.login_off')}</option>
				</select>
				<p class="shell-hint">{webLogin === 'off' ? t('web.login_off_hint') : t('web.login_hint')}</p>
			</div>
			{#if webLogin === 'custom'}
				<Input label={t('web.sel_username')} bind:value={webUserSel} placeholder="#username" disabled={saving} />
				<Input label={t('web.sel_password')} bind:value={webPassSel} placeholder="input[type=password]" disabled={saving} />
				<Input label={t('web.sel_submit')} bind:value={webSubmitSel} placeholder="button[type=submit]" disabled={saving} />
			{/if}
			{#if webLogin !== 'off'}
				<label class="jump-toggle">
					<input type="checkbox" bind:checked={webSubmit} disabled={saving} />
					<span class="jump-toggle-text">{t('web.submit')}</span>
				</label>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="web-open">{t('web.open_in')}</label>
				<select id="web-open" class="via-select" bind:value={webOpenIn} disabled={saving}>
					<option value="">{isMobile() ? t('web.open_browser') : t('web.open_window')}</option>
					{#if !isMobile()}<option value="browser">{t('web.open_browser')}</option>{/if}
				</select>
				<p class="shell-hint">{webOpenIn === 'browser' || isMobile() ? t('web.open_browser_hint') : t('web.open_window_hint')}</p>
			</div>
			{#if webOpenIn !== 'browser' && !isMobile()}
				<div class="shell-field">
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={webPopups} disabled={saving} />
						<span class="jump-toggle-text">{t('web.popups')}</span>
					</label>
					<p class="shell-hint">{t('web.popups_hint')}</p>
				</div>
				<div class="shell-field">
					<label class="via-label" for="web-storage">{t('web.storage')}</label>
					<select id="web-storage" class="via-select" bind:value={webStorage} disabled={saving}>
						<option value="">{t('web.storage_session')}</option>
						<option value="profile">{t('web.storage_profile')}</option>
						<option value="temporary">{t('web.storage_temporary')}</option>
					</select>
					{#if webStorage === 'profile'}
						<Input label={t('web.profile')} bind:value={webProfile} placeholder="pve-cluster" disabled={saving} />
					{/if}
					<p class="shell-hint">{webStorage === 'profile' ? t('web.storage_profile_hint') : webStorage === 'temporary' ? t('web.storage_temporary_hint') : t('web.storage_session_hint')}</p>
					{#if editSession && webStorage === ''}
						<div class="key-path-row">
							<Button variant="secondary" size="sm" onclick={clearWebData} disabled={saving || webDataCleared}>
								{webDataCleared ? t('web.data_cleared') : t('web.clear_data')}
							</Button>
						</div>
					{/if}
				</div>
				{#if editSession}
					<div class="shell-field">
						<span class="via-label">{t('web.certs')}</span>
						{#if webCerts.length === 0}
							<p class="shell-hint">{t('web.certs_none')}</p>
						{:else}
							{#each webCerts as c (c.sha256)}
								<div class="key-path-row">
									<code class="web-fp" title={c.sha256}>{c.host ? `${c.host} · ` : ''}{c.sha256}</code>
									<Button variant="secondary" size="sm" onclick={() => removeWebCert(c.sha256)} disabled={saving}>{t('web.cert_remove')}</Button>
								</div>
							{/each}
						{/if}
						<div class="key-path-row">
							<div class="key-path-input">
								<Input bind:value={webCertTyped} placeholder={t('web.cert_add_placeholder')} disabled={saving} />
							</div>
							<Button variant="secondary" size="sm" onclick={addWebCert} disabled={saving || !webCertTyped.trim()}>{t('web.cert_add')}</Button>
						</div>
						{#if webCertError}<p class="shell-hint web-error">{webCertError}</p>{/if}
						<p class="shell-hint">{t('web.certs_hint')}</p>
					</div>
				{/if}
			{/if}
		{:else if kind === 'serial'}
			<!-- A serial line has no login of its own; the device's console may
			     ask for one, typed in the terminal. -->
			<div class="row">
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-baud">{t('serial.speed')}</label>
					<select id="serial-baud" class="via-select" bind:value={serialOptions.baud_rate} disabled={saving}>
						{#each baudRates as b (b)}
							<option value={b}>{b}</option>
						{/each}
					</select>
				</div>
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-data-bits">{t('serial.data_bits')}</label>
					<select id="serial-data-bits" class="via-select" bind:value={serialOptions.data_bits} disabled={saving}>
						{#each [8, 7, 6, 5] as b (b)}
							<option value={b}>{b}</option>
						{/each}
					</select>
				</div>
			</div>
			<div class="row">
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-parity">{t('serial.parity')}</label>
					<select id="serial-parity" class="via-select" bind:value={serialOptions.parity} disabled={saving}>
						<option value="none">{t('serial.parity_none')}</option>
						<option value="odd">{t('serial.parity_odd')}</option>
						<option value="even">{t('serial.parity_even')}</option>
					</select>
				</div>
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-stop-bits">{t('serial.stop_bits')}</label>
					<select id="serial-stop-bits" class="via-select" bind:value={serialOptions.stop_bits} disabled={saving}>
						<option value={1}>1</option>
						<option value={2}>2</option>
					</select>
				</div>
			</div>
			<div class="shell-field">
				<label class="via-label" for="serial-flow">{t('serial.flow_control')}</label>
				<select id="serial-flow" class="via-select" bind:value={serialOptions.flow_control} disabled={saving}>
					<option value="none">{t('serial.flow_none')}</option>
					<option value="software">{t('serial.flow_software')}</option>
					<option value="hardware">{t('serial.flow_hardware')}</option>
				</select>
			</div>
			<div class="row">
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-newline">{t('session.telnet_enter')}</label>
					<select id="serial-newline" class="via-select" bind:value={serialOptions.newline} disabled={saving}>
						<option value="cr">CR</option>
						<option value="crlf">CR LF</option>
						<option value="lf">LF</option>
					</select>
				</div>
				<div class="shell-field telnet-half">
					<label class="via-label" for="serial-backspace">{t('session.telnet_backspace')}</label>
					<select id="serial-backspace" class="via-select" bind:value={serialOptions.backspace} disabled={saving}>
						<option value="del">DEL (^?)</option>
						<option value="ctrlh">Ctrl+H (^H)</option>
					</select>
				</div>
			</div>
			<div class="shell-field">
				<label class="jump-toggle">
					<input type="checkbox" bind:checked={serialOptions.local_echo} disabled={saving} />
					<span class="jump-toggle-text">{t('serial.local_echo')}</span>
				</label>
				<p class="shell-hint">{t('serial.hint')}</p>
			</div>
		{:else if kind === 'ftp'}
			<!-- A password login, sent inside TLS unless plain FTP is chosen.
			     No user name: anonymous. -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
					<p class="shell-hint">{t('ftp.login_hint')}</p>
				</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="ftp-tls">{t('ftp.encryption')}</label>
				<select id="ftp-tls" class="via-select" value={ftpTls} onchange={(e) => setFtpTls(e.currentTarget.value as '' | 'implicit' | 'none')} disabled={saving}>
					<option value="">{t('ftp.tls_explicit')}</option>
					<option value="implicit">{t('ftp.tls_implicit')}</option>
					<option value="none">{t('ftp.tls_none')}</option>
				</select>
				<p class="shell-hint">{ftpTls === 'none' ? t('ftp.tls_none_hint') : t('ftp.tls_hint')}</p>
			</div>
		{:else if kind === 's3'}
			<!-- Access key (the user name) and secret key (the password). -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('s3.secret_key')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
				</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="s3-provider">{t('s3.provider')}</label>
				<select id="s3-provider" class="via-select" value="" onchange={(e) => { pickS3Provider(e.currentTarget.value); e.currentTarget.value = ''; }} disabled={saving}>
					<option value="">{t('s3.provider_pick')}</option>
					{#each S3_PROVIDERS as p (p.id)}
						<option value={p.id}>{p.label}</option>
					{/each}
				</select>
				<p class="shell-hint">{t('s3.provider_hint')}</p>
			</div>
			<Input label={t('s3.region')} bind:value={s3Region} placeholder={t('s3.region_auto')} disabled={saving} />
			<Input label={t('s3.bucket')} bind:value={s3Bucket} placeholder={t('s3.bucket_all')} disabled={saving} />
			<div class="shell-field">
				<label class="via-label" for="s3-style">{t('s3.addressing')}</label>
				<select id="s3-style" class="via-select" bind:value={s3Style} disabled={saving}>
					<option value="">{t('s3.addressing_auto')}</option>
					<option value="path">{t('s3.addressing_path')}</option>
					<option value="virtual">{t('s3.addressing_virtual')}</option>
				</select>
				<p class="shell-hint">{t('s3.addressing_hint')}</p>
			</div>
			<div class="shell-field">
				<label class="jump-toggle">
					<input type="checkbox" checked={s3Http} onchange={(e) => setS3Http(e.currentTarget.checked)} disabled={saving} />
					<span class="jump-toggle-text">{t('s3.http')}</span>
				</label>
				{#if s3Http}<p class="shell-hint">{t('s3.http_hint')}</p>{/if}
			</div>
		{:else if kind === 'bmc'}
			<!-- A Redfish login: the BMC's own user (root on an iDRAC,
			     Administrator on an iLO). -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
				</div>
			{/if}
			<p class="shell-hint">{t('bmc.editor_hint')}</p>
			<div class="shell-field">
				<span class="via-label">{t('bmc.editor_vnc')}</span>
				<Input label={t('bmc.vnc_port')} bind:value={bmcVncPort} placeholder={String(BMC_VNC_PORT)} disabled={saving} />
				<Input type="password" label={t('bmc.vnc_password')} bind:value={bmcVncPassword} placeholder={t('session.stored_encrypted')} disabled={saving} />
				<label class="jump-toggle">
					<input type="checkbox" bind:checked={bmcVncTls} disabled={saving} />
					<span class="jump-toggle-text">{t('bmc.vnc_tls')}</span>
				</label>
				<p class="shell-hint">{t('bmc.editor_vnc_hint')}</p>
			</div>
		{:else if kind === 'proxmox'}
			<!-- A Proxmox VE or Backup Server login: a user in a realm, and
			     optionally an API token the pages use instead. -->
			<div class="shell-field">
				<label class="via-label" for="pve-realm">{t('proxmox.realm')}</label>
				<select id="pve-realm" class="via-select" bind:value={pveRealm} disabled={saving}>
					<option value="pam">{t('proxmox.realm_pam')}</option>
					<option value="pve">{t('proxmox.realm_pve')}</option>
					<option value="pbs">{t('proxmox.realm_pbs')}</option>
					<option value="other">{t('proxmox.realm_other')}</option>
				</select>
				{#if pveRealm === 'other'}
					<Input label={t('proxmox.realm_name')} bind:value={pveRealmOther} placeholder="ad" disabled={saving} />
				{/if}
				<p class="shell-hint">{t('proxmox.realm_hint')}</p>
			</div>
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
				</div>
			{/if}
			<Input label={t('proxmox.token_id')} bind:value={pveTokenId} placeholder="root@pam!reacher" disabled={saving} />
			{#if pveTokenId.trim()}
				<Input label={t('proxmox.token_secret')} type="password" bind:value={pveTokenSecret} placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" disabled={saving} />
			{/if}
			<p class="shell-hint">{t('proxmox.editor_hint')}</p>
		{:else if kind === 'mqtt'}
			<!-- A broker login (optional), how to reach the broker, and what
			     to subscribe to on connect. -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
				</div>
			{/if}
			<div class="shell-field">
				<label class="via-label" for="mqtt-transport">{t('mqtt.transport')}</label>
				<select id="mqtt-transport" class="via-select" value={mqttTransport} onchange={(e) => setMqttTransport(e.currentTarget.value as 'tcp' | 'tls' | 'ws' | 'wss')} disabled={saving}>
					<option value="tcp">{t('mqtt.transport_tcp')}</option>
					<option value="tls">{t('mqtt.transport_tls')}</option>
					<option value="ws">{t('mqtt.transport_ws')}</option>
					<option value="wss">{t('mqtt.transport_wss')}</option>
				</select>
				{#if mqttTransport === 'tcp' || mqttTransport === 'ws'}
					<p class="shell-hint">{t('mqtt.transport_plain_hint')}</p>
				{/if}
			</div>
			{#if mqttTransport === 'ws' || mqttTransport === 'wss'}
				<Input label={t('mqtt.ws_path')} bind:value={mqttWsPath} placeholder="/mqtt" disabled={saving} />
			{/if}
			<div class="shell-field">
				<label class="via-label" for="mqtt-subs">{t('mqtt.subscriptions')}</label>
				<textarea id="mqtt-subs" class="spice-ca" rows="3" bind:value={mqttSubscriptions} placeholder={'#\n$SYS/#'} spellcheck="false" disabled={saving}></textarea>
				<p class="shell-hint">{t('mqtt.subscriptions_hint')}</p>
			</div>
			<Input label={t('mqtt.client_id')} bind:value={mqttClientId} placeholder={t('mqtt.client_id_placeholder')} disabled={saving} />
			<Input label={t('mqtt.keep_alive')} bind:value={mqttKeepAlive} type="number" placeholder="60" disabled={saving} />
			{#if mqttTransport === 'tls' || mqttTransport === 'wss'}
				<div class="shell-field">
					<label class="via-label" for="mqtt-cert">{t('mqtt.client_cert')}</label>
					<textarea id="mqtt-cert" class="spice-ca" rows="3" bind:value={mqttClientCert} placeholder="-----BEGIN CERTIFICATE-----" spellcheck="false" disabled={saving}></textarea>
					<label class="via-label" for="mqtt-key">{t('mqtt.client_key')}</label>
					<textarea id="mqtt-key" class="spice-ca" rows="3" bind:value={mqttClientKey} placeholder="-----BEGIN PRIVATE KEY-----" spellcheck="false" disabled={saving}></textarea>
					<p class="shell-hint">{t('mqtt.client_cert_hint')}</p>
				</div>
			{/if}
		{:else if kind === 'winbox'}
			<!-- WinBox logs in by itself with what is saved here; how the
			     password reaches it is Settings' choice (Sessions). -->
			{#if !usedCredential && !personal}
				<div class="shell-field">
					<SecretRefField approvable label={t('session.password_optional')} bind:value={password} bind:secretRef={passwordRef} placeholder={t('session.stored_encrypted')} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
					{@render pastPasswords()}
				</div>
			{/if}
			<p class="shell-hint">{t('winbox.editor_hint')}</p>
		{:else if kind === 'wsl'}
			<!-- wsl.exe signs in by itself: no password, key, jump host, proxy or
			     ssh_config here. Only which Linux user, if not the distro's default. -->
			<div class="shell-field">
				<Input label={t('session.wsl_user')} bind:value={username} placeholder={t('session.wsl_user_placeholder')} disabled={saving} />
				<p class="shell-hint">{t('session.wsl_user_hint')}</p>
			</div>
		{:else}
		{#if !usedCredential && !personal}
		<div class="auth-section">
			<span class="auth-label">{t('session.auth_method')}</span>
			<div class="auth-toggle">
				<button
					type="button"
					class="auth-btn"
					class:active={authType === 'Password'}
					disabled={saving}
					onclick={() => (authType = 'Password')}
				>
					{t('session.auth_password')}
				</button>
				<button
					type="button"
					class="auth-btn"
					class:active={authType === 'Key'}
					disabled={saving}
					onclick={() => (authType = 'Key')}
				>
					{t('session.auth_key')}
				</button>
				<button
					type="button"
					class="auth-btn"
					class:active={authType === 'Agent'}
					disabled={saving}
					onclick={() => (authType = 'Agent')}
				>
					{t('session.auth_agent')}
				</button>
				<button
					type="button"
					class="auth-btn"
					class:active={authType === 'Manager'}
					disabled={saving}
					onclick={() => (authType = 'Manager')}
				>
					{t('session.auth_manager')}
				</button>
			</div>
		</div>

		{#if authType === 'Password'}
			<Input label={t('session.password_optional')} type="password" bind:value={password} placeholder={t('session.stored_encrypted')} disabled={saving} />
			{@render pastPasswords()}
		{:else if authType === 'Manager'}
			<SecretRefField approvable refOnly label={t('session.password_from_manager')} bind:value={password} bind:secretRef={passwordRef} disabled={saving} onpick={(e) => (username = nameFromEntry(username, e))} />
		{:else if authType === 'Key'}
			<KeyPicker bind:path={keyPath} bind:keyId disabled={saving} />
			{#if !keyId}
				<SecretRefField approvable label={t('session.passphrase_optional')} bind:value={keyPassphrase} bind:secretRef={keyPassphraseRef} placeholder={t('session.stored_encrypted')} disabled={saving} />
			{/if}
			<div class="shell-field">
				<label class="jump-toggle">
					<input type="checkbox" bind:checked={tryAgentKeys} disabled={saving} />
					<span class="jump-toggle-text">{t('session.try_agent_keys')}</span>
				</label>
				<p class="shell-hint">{t('session.try_agent_keys_hint')}</p>
			</div>
		{/if}
		{/if}

		<div class="jump-section">
			<label class="jump-toggle">
				<input type="checkbox" bind:checked={jumpEnabled} disabled={saving} />
				<span class="jump-toggle-text">{t('session.jump_host_enable')}</span>
			</label>

			{#if jumpEnabled}
				<p class="jump-hint">{t('session.jump_host_hint')}</p>

				{#each jumpHops as hop, i (i)}
					<div class="jump-hop">
						<div class="jump-hop-header">
							<span class="jump-hop-label">{t('session.jump_hop', { n: String(i + 1) })}</span>
							<button type="button" class="jump-hop-remove" onclick={() => removeHop(i)} disabled={saving}>
								{t('session.jump_remove_hop')}
							</button>
						</div>
						<div class="row">
							<div class="field-host">
								<Input label={t('session.host')} bind:value={hop.host} placeholder="bastion.example.com" disabled={saving} />
							</div>
							<div class="field-port">
								<Input label={t('session.port')} bind:value={hop.port} type="number" placeholder="22" disabled={saving} />
							</div>
						</div>
						{#if credentials.length > 0 || hop.credentialId || sessionVault !== null}
							<div class="shell-field">
								<label class="via-label" for={`hop-login-${i}`}>{t('credential.login')}</label>
								<select id={`hop-login-${i}`} class="via-select" value={hop.credentialId} onchange={(e) => pickHopCredential(hop, e.currentTarget.value)} disabled={saving}>
									<option value="">{t('credential.own_login_hop')}</option>
									{#if sessionVault !== null || hopPersonal(hop)}
										<option value={PERSONAL_LOGIN}>{t('credential.personal_login')}</option>
									{/if}
									{#each credentials as c (c.id)}
										<option value={c.id}>{c.name} ({c.username})</option>
									{/each}
									{#if hop.credentialId && !hopPersonal(hop) && !hopCredential(hop)}
										<option value={hop.credentialId}>{t('credential.missing')}</option>
									{/if}
								</select>
								{#if hopPersonal(hop)}
									<p class="shell-hint">{t('credential.personal_hint_hop')}</p>
									<p class="shell-hint">{myHopPersonal(hop) ? t('credential.personal_yours_hop', { name: myHopPersonal(hop) ?? '' }) : t('credential.personal_yours_none')}</p>
								{:else if hopCredential(hop)}
									<p class="shell-hint">{t('credential.login_hint', { username: hopCredential(hop)?.username ?? '' })}</p>
								{:else if hop.credentialId}
									<p class="shell-hint">{t('credential.missing_hint')}</p>
								{/if}
							</div>
						{/if}
						{#if hopPersonal(hop)}
						<Input label={t('credential.personal_username')} bind:value={hop.username} placeholder="root" disabled={saving} />
						{:else if !hopCredential(hop)}
						<Input label={t('session.username')} bind:value={hop.username} placeholder="root" disabled={saving} />

						<div class="auth-section">
							<span class="auth-label">{t('session.auth_method')}</span>
							<div class="auth-toggle">
								<button type="button" class="auth-btn" class:active={hop.authType === 'Password'} disabled={saving} onclick={() => (hop.authType = 'Password')}>
									{t('session.auth_password')}
								</button>
								<button type="button" class="auth-btn" class:active={hop.authType === 'Key'} disabled={saving} onclick={() => (hop.authType = 'Key')}>
									{t('session.auth_key')}
								</button>
								<button type="button" class="auth-btn" class:active={hop.authType === 'Agent'} disabled={saving} onclick={() => (hop.authType = 'Agent')}>
									{t('session.auth_agent')}
								</button>
								<button type="button" class="auth-btn" class:active={hop.authType === 'Manager'} disabled={saving} onclick={() => (hop.authType = 'Manager')}>
									{t('session.auth_manager')}
								</button>
							</div>
						</div>

						{#if hop.authType === 'Password'}
							<Input label={t('session.password_optional')} type="password" bind:value={hop.password} disabled={saving} />
						{:else if hop.authType === 'Manager'}
							<SecretRefField approvable refOnly label={t('session.password_from_manager')} bind:value={hop.password} bind:secretRef={hop.passwordRef} disabled={saving} onpick={(e) => (hop.username = nameFromEntry(hop.username, e))} />
						{:else if hop.authType === 'Key'}
							<div class="key-path-row">
								<div class="key-path-input">
									<Input label={t('session.key_path')} bind:value={hop.keyPath} placeholder="~/.ssh/id_rsa" disabled={saving} />
								</div>
								<Button variant="secondary" size="sm" onclick={() => browseKey((p) => (hop.keyPath = p))} disabled={saving}>
									{t('session.browse_key')}
								</Button>
							</div>
							<SecretRefField approvable label={t('session.passphrase_optional')} bind:value={hop.keyPassphrase} bind:secretRef={hop.keyPassphraseRef} disabled={saving} />
						{/if}
						{/if}
					</div>
				{/each}

				<button type="button" class="jump-add-btn" onclick={addHop} disabled={saving}>
					+ {t('session.jump_add_hop')}
				</button>
			{/if}
		</div>

		<div class="proxy-section">
			<label class="proxy-toggle">
				<input type="checkbox" bind:checked={proxyEnabled} disabled={saving} />
				<span class="proxy-toggle-text">{t('proxy.connect_via')}</span>
			</label>

			{#if proxyEnabled}
				<div class="proxy-fields">
					<div class="proxy-type-row">
						<button type="button" class="proxy-type-btn" class:active={proxyType === 'socks5'} onclick={() => (proxyType = 'socks5')} disabled={saving}>SOCKS5</button>
						<button type="button" class="proxy-type-btn" class:active={proxyType === 'socks4'} onclick={() => (proxyType = 'socks4')} disabled={saving}>SOCKS4</button>
						<button type="button" class="proxy-type-btn" class:active={proxyType === 'http'} onclick={() => (proxyType = 'http')} disabled={saving}>HTTP</button>
					</div>
					<div class="row">
						<div class="field-host">
							<Input label={t('proxy.host')} bind:value={proxyHost} placeholder="127.0.0.1" disabled={saving} />
						</div>
						<div class="field-port">
							<Input label={t('session.port')} bind:value={proxyPort} type="number" placeholder="9050" disabled={saving} />
						</div>
					</div>
					<div class="row">
						<div class="field-host">
							<Input label={t('proxy.username_optional')} bind:value={proxyUsername} placeholder="" disabled={saving} />
						</div>
						<div class="field-host">
							<SecretRefField approvable label={t('session.password_optional')} bind:value={proxyPassword} bind:secretRef={proxyPasswordRef} disabled={saving} onpick={(e) => { if (!proxyUsername.trim() && e.username) proxyUsername = e.username; }} />
						</div>
					</div>
					<p class="proxy-hint">
						{#if proxyType === 'socks5'}
							{t('proxy.hint_socks5')}
						{:else if proxyType === 'http'}
							{t('proxy.hint_http')}
						{:else}
							{t('proxy.hint_socks4')}
						{/if}
					</p>
				</div>
			{/if}
		</div>

		{#key source?.id ?? 'new'}
			<SshOptionsSection
				bind:this={sshSection}
				bind:options={sshOptions}
				{host}
				port={parseInt(portStr, 10) || 22}
				{username}
				disabled={saving}
			/>
		{/key}
		{#if kind === 'ssh' && editSession}
			{#key editSession.id}
				<SessionHostKeys sessionId={editSession.id} initial={editSession.host_keys} disabled={saving} />
			{/key}
		{/if}
		{/if}

		</div>
		<div class="column">
		{#if wide}<span class="column-title">{opensTerminal ? t('session.column_terminal') : t('session.column_organising')}</span>{/if}
		<Input label={t('session.tags')} bind:value={tagsStr} placeholder={kind === 'rdp' ? 'office, windows' : 'production, web, linux'} disabled={saving} />

		{#if kind === 'ssh' || kind === 'telnet' || kind === 'vnc' || kind === 'spice' || kind === 'winbox' || kind === 'bmc' || kind === 'web'}
			<div class="folder-section">
				<span class="folder-label">{t('session.os_icon')}</span>
				<div class="os-row">
					<OsIconSelect options={osIconOptions} bind:value={osChoice} disabled={saving} />
					{#if kind === 'ssh' && !osChoice && autoOs}
						<Button variant="secondary" size="sm" onclick={() => (osCleared = true)} disabled={saving}>
							{t('session.os_clear')}
						</Button>
					{/if}
				</div>
				{#if kind === 'ssh' && !osChoice && osCleared}
					<span class="os-cleared">{t('session.os_cleared')}</span>
				{/if}
			</div>
		{/if}

		{#if vaultFolders.length > 0}
			<div class="folder-section">
				<span class="folder-label">{t('session.folder')}</span>
				<select class="folder-select" bind:value={folderIdStr} disabled={saving}>
					<option value="">{t('session.no_folder')}</option>
					{#each vaultFolders as folder (folder.id)}
						<option value={folder.id}>{folderPath(folder.id, folders)}</option>
					{/each}
				</select>
			</div>
		{/if}

		{#if opensTerminal}
			<Disclosure title={t('termtheme.session_title')} summary={colorsSummary} bind:open={colorsOpen}>
				<TerminalThemeList
					selected={terminalTheme}
					onselect={(id) => (terminalTheme = id)}
					noneLabel={t('termtheme.session_default')}
					nonePalette={terminalPalette(null)}
					disabled={saving}
				/>
				<p class="colors-hint">{t('termtheme.session_hint')}</p>
			</Disclosure>
			<div class="folder-section">
				<span class="folder-label">{t('cursor.session_label')}</span>
				<div class="cursor-choices">
					<select class="folder-select" bind:value={cursorChoice} disabled={saving} aria-label={t('cursor.session_label')}>
						<option value="">{t('cursor.session_default', { style: t(`cursor.style_${getSettings().terminalCursorStyle}`) })}</option>
						<option value="block">{t('cursor.style_block')}</option>
						<option value="underline">{t('cursor.style_underline')}</option>
						<option value="bar">{t('cursor.style_bar')}</option>
					</select>
					<select class="folder-select" bind:value={blinkChoice} disabled={saving} aria-label={t('cursor.blink')}>
						<option value="">{getSettings().terminalCursorBlink ? t('cursor.blink_default_on') : t('cursor.blink_default_off')}</option>
						<option value="on">{t('cursor.blink_on')}</option>
						<option value="off">{t('cursor.blink_off')}</option>
					</select>
				</div>
			</div>
			<div class="folder-section">
				<span class="folder-label">{t('history.session_label')}</span>
				<select class="folder-select" bind:value={historyChoice} disabled={saving}>
					<option value="">{t('history.session_default')}</option>
					<option value="off">{t('history.mode_off')}</option>
					<option value="commands">{t('history.mode_commands')}</option>
					<option value="output">{t('history.mode_output')}</option>
				</select>
			</div>
		{/if}

		{#if termSsh}
			<div class="folder-section">
				<label class="folder-label" for="session-term-type">{t('session.term_type')}</label>
				<input id="session-term-type" class="field-input" list="session-term-types" bind:value={termType} placeholder="xterm-256color" spellcheck="false" autocapitalize="off" autocomplete="off" disabled={saving} />
				<datalist id="session-term-types">
					{#each TERMINAL_TYPES as tt (tt)}<option value={tt}></option>{/each}
				</datalist>
				<p class="shell-hint">{t('session.term_type_hint')}</p>
			</div>
			<div class="folder-section">
				<span class="folder-label">{t('session.telnet_backspace')}</span>
				<select class="folder-select" bind:value={backspaceChoice} disabled={saving}>
					<option value="">DEL (^?, ASCII 127)</option>
					<option value="ctrlh">Ctrl+H (^H, ASCII 8)</option>
				</select>
			</div>
			<div class="folder-section">
				<span class="folder-label">{t('session.encoding')}</span>
				<select class="folder-select" bind:value={encodingChoice} disabled={saving}>
					<option value="">UTF-8</option>
					{#each TERMINAL_ENCODINGS.filter((e) => e !== 'UTF-8') as enc (enc)}
						<option value={enc}>{enc}</option>
					{/each}
					{#if encodingChoice && !TERMINAL_ENCODINGS.includes(encodingChoice)}
						<option value={encodingChoice}>{encodingChoice}</option>
					{/if}
				</select>
				<p class="shell-hint">{t('session.encoding_hint')}</p>
			</div>
		{/if}

		{#if termSsh || kind === 'wsl'}
			<div class="folder-section">
				<span class="folder-label">{t('session.monitoring')}</span>
				<select class="folder-select" bind:value={monitoringChoice} disabled={saving}>
					<option value="">{getSettings().serverMonitoring ? t('session.monitoring_default_on') : t('session.monitoring_default_off')}</option>
					<option value="on">{t('session.monitoring_on')}</option>
					<option value="off">{t('session.monitoring_off')}</option>
				</select>
			</div>
		{/if}

		{#if termSsh && (!isMobile() || x11Desktop)}
			<div class="folder-section">
				<span class="folder-label">{t('x11desktop.label')}</span>
				<select class="folder-select" bind:value={x11Desktop} disabled={saving}>
					<option value="">{t('x11desktop.off')}</option>
					{#each X11_DESKTOPS as d (d)}
						<option value={d}>{t(`x11desktop.${d}`)}</option>
					{/each}
				</select>
			</div>
			{#if x11Desktop === 'custom'}
				<div class="shell-field">
					<Input label={t('x11desktop.command')} bind:value={x11Command} placeholder="i3" disabled={saving} />
				</div>
			{/if}
			{#if x11Desktop}
				<p class="shell-hint">{t('x11desktop.hint')}</p>
			{/if}
		{/if}

		{#if termSsh && !x11Desktop}
			<div class="shell-field">
				<Input label={t('session.login_shell_optional')} bind:value={shell} placeholder="fish -l" disabled={saving} />
				<p class="shell-hint">{t('session.login_shell_hint')}</p>
			</div>
		{/if}

		{#if tmuxKind}
			<div class="folder-section">
				<span class="folder-label">{kind === 'wsl' ? t('tmux.session_label_wsl') : t('tmux.session_label')}</span>
				<select class="folder-select" bind:value={tmuxChoice} disabled={saving}>
					<option value="">{tmuxFolderOn ? t('tmux.session_folder_on') : t('tmux.session_folder_off')}</option>
					<option value="attach">{t('tmux.mode_attach')}</option>
					{#if kind === 'ssh'}<option value="ask">{t('tmux.mode_ask')}</option>{/if}
					<option value="off">{t('tmux.mode_off')}</option>
				</select>
			</div>
			{#if tmuxOn}
				<div class="folder-section">
					<span class="folder-label">{t('tmux.program_label')}</span>
					<select class="folder-select" bind:value={tmuxProgram} disabled={saving}>
						<option value="tmux">tmux</option>
						<option value="byobu">Byobu</option>
						<option value="zellij">Zellij</option>
					</select>
				</div>
				{#if tmuxProgram !== 'tmux'}<p class="shell-hint">{tmuxProgram === 'byobu' ? t('tmux.byobu_hint') : t('tmux.zellij_hint')}</p>{/if}
				<div class="shell-field">
					<label class="via-label" for="session-tmux-name">{t('tmux.name_label')}</label>
					<input id="session-tmux-name" class="field-input" bind:value={tmuxName} placeholder={defaultSessionName(tmuxProgram)} spellcheck="false" autocomplete="off" disabled={saving} />
					<p class="shell-hint">{tmuxChoice === 'ask' ? t('tmux.ask_hint') : t('tmux.session_hint')}</p>
				</div>
				{#if tmuxProgram !== 'zellij'}
				<div class="shell-field">
					<label class="jump-toggle">
						<input type="checkbox" bind:checked={tmuxMouse} disabled={saving} />
						<span class="jump-toggle-text">{t('tmux.mouse')}</span>
					</label>
					<p class="shell-hint">{t('tmux.mouse_hint')}</p>
				</div>
				{/if}
			{/if}
		{/if}

		{#if kind !== 'serial' && kind !== 'wsl'}
			<Disclosure title={t('session.wol')} summary={wolSummary} bind:open={wolOpen}>
				<div class="docs">
					<div class="shell-field">
						<label class="via-label" for="session-wol-mac">{t('net.mac')}</label>
						<input id="session-wol-mac" class="field-input" class:invalid={wolMacBad} bind:value={wolMac} placeholder="00:11:22:AA:BB:CC" spellcheck="false" autocomplete="off" autocapitalize="off" disabled={saving} />
						{#if wolMacBad}<p class="shell-hint">{t('net.bad_mac')}</p>{/if}
					</div>
					<div class="field-row">
						<input class="field-input wol-broadcast" bind:value={wolBroadcast} placeholder="255.255.255.255" aria-label={t('net.broadcast')} title={t('net.broadcast')} spellcheck="false" autocomplete="off" autocapitalize="off" disabled={saving} />
						<input class="field-input wol-port" type="number" min="1" max="65535" bind:value={wolPort} placeholder="9" aria-label={t('net.udp_port')} title={t('net.udp_port')} disabled={saving} />
					</div>
					<p class="shell-hint">{t('session.wol_hint')}</p>
				</div>
			</Disclosure>
		{/if}

		<Disclosure title={t('session.docs')} summary={docsSummary} bind:open={docsOpen}>
			<div class="docs">
				<div class="shell-field">
					<label class="via-label" for="session-notes">{t('session.notes')}</label>
					<textarea id="session-notes" class="notes-input" rows="5" bind:value={notes} placeholder={t('session.notes_placeholder')} disabled={saving}></textarea>
				</div>
				<div class="shell-field">
					<span class="via-label">{t('session.custom_fields')}</span>
					{#each customFields as field, i (i)}
						<div class="field-row">
							<input class="field-input field-name" bind:value={field.name} placeholder={t('session.field_name')} aria-label={t('session.field_name')} disabled={saving} />
							<input class="field-input field-value" type={field.hidden && !field.shown ? 'password' : 'text'} bind:value={field.value} placeholder={t('session.field_value')} aria-label={t('session.field_value')} disabled={saving} />
							{#if field.hidden}
								<button type="button" class="field-btn" onclick={() => (field.shown = !field.shown)} title={field.shown ? t('session.field_conceal') : t('session.field_reveal')} aria-label={field.shown ? t('session.field_conceal') : t('session.field_reveal')} disabled={saving}>
									<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
										{#if field.shown}
											<path d="M17.94 17.94A10 10 0 0 1 12 20C5 20 1 12 1 12a18 18 0 0 1 5.06-5.94M9.9 4.24A9 9 0 0 1 12 4c7 0 11 8 11 8a18 18 0 0 1-2.16 3.19M1 1l22 22"/>
										{:else}
											<path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8S1 12 1 12z"/><circle cx="12" cy="12" r="3"/>
										{/if}
									</svg>
								</button>
							{/if}
							<label class="field-hidden" title={t('session.field_hidden_hint')}>
								<input type="checkbox" bind:checked={field.hidden} onchange={() => (field.shown = !field.hidden)} disabled={saving} />
								{t('session.field_hidden')}
							</label>
							<button type="button" class="field-btn" onclick={() => removeField(i)} title={t('session.field_remove')} aria-label={t('session.field_remove')} disabled={saving}>×</button>
						</div>
					{/each}
					<button type="button" class="jump-add-btn" onclick={addField} disabled={saving}>
						+ {t('session.field_add')}
					</button>
				</div>
			</div>
		</Disclosure>
		</div>
		</div>
		{/if}

		{#if error}
			<div class="error-message">{error}</div>
		{/if}
	</svelte:element>

	{#snippet actions()}
		<Button variant="secondary" onclick={handleClose} disabled={saving}>
			{t('common.cancel')}
		</Button>
		{#if !devopsPicked}
		<Button variant="primary" onclick={handleSave} disabled={!canSave}>
			{#if saving}
				<span class="spinner"></span>
				{t('session.saving')}
			{:else}
				{isEditing ? t('session.update_session') : t('session.save_session')}
			{/if}
		</Button>
		{/if}
	{/snippet}
</Modal>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.row {
		display: flex;
		gap: 10px;
		align-items: flex-start;
	}

	.telnet-half {
		flex: 1;
		min-width: 0;
	}

	.link-btn {
		background: none;
		border: none;
		padding: 0;
		color: var(--color-accent);
		font: inherit;
		cursor: pointer;
	}

	.link-btn:hover {
		text-decoration: underline;
	}

	.field-host {
		flex: 1;
		min-width: 0;
	}

	.field-port {
		width: 80px;
		flex-shrink: 0;
	}

	.key-path-row {
		display: flex;
		align-items: flex-end;
		gap: 8px;
	}

	.key-path-input {
		flex: 1;
		min-width: 0;
	}

	.folder-section {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.os-row {
		display: flex;
		align-items: center;
		gap: 8px;
	}

	.os-cleared {
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
	}

	.folder-label {
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--color-text-secondary);
	}

	.folder-select {
		padding: 6px 10px;
		background: var(--color-bg-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: 0.75rem;
		outline: none;
	}

	.cursor-choices {
		display: flex;
		gap: 6px;
	}

	.cursor-choices .folder-select {
		flex: 1;
		min-width: 0;
	}

	.folder-select:focus {
		border-color: var(--color-accent);
	}

	.auth-section {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.auth-label {
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--color-text-secondary);
	}

	.shell-field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.docs {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.colors-hint {
		margin: 6px 0 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.notes-input,
	.field-input {
		padding: 6px 10px;
		background: var(--color-bg-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: 0.75rem;
		outline: none;
	}

	.notes-input {
		resize: vertical;
		min-height: 80px;
		line-height: 1.4;
	}

	.notes-input:focus,
	.field-input:focus {
		border-color: var(--color-accent);
	}

	.field-row {
		display: flex;
		align-items: center;
		gap: 6px;
	}

	.field-name {
		width: 30%;
		min-width: 0;
	}

	.wol-broadcast {
		flex: 1;
		min-width: 0;
	}

	.wol-port {
		width: 72px;
		flex: none;
	}

	.field-input.invalid {
		border-color: var(--color-danger);
	}

	.field-value {
		flex: 1;
		min-width: 0;
	}

	.field-hidden {
		display: flex;
		align-items: center;
		gap: 4px;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		white-space: nowrap;
		cursor: pointer;
	}

	.field-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		flex-shrink: 0;
		border: none;
		border-radius: 4px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		font-size: 1rem;
	}

	.field-btn:hover:not(:disabled) {
		background: var(--color-surface-hover);
		color: var(--color-text-primary);
	}

	.shell-hint {
		margin: 0;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	/* A segmented control: a recessed track, the choice raised out of it.
	   A solid accent fill on two of these stacked was the loudest thing in
	   the dialog, louder than Save. */
	.auth-toggle {
		display: flex;
		gap: 2px;
		padding: 3px;
		background: var(--color-bg-primary);
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
	}

	/* The protocols: as many to a row as fit, then the next row. A grid,
	   so the rows line up and every button is as wide as its neighbours. */
	/* A scrollbar that comes and goes would shift the columns sideways. */
	:global(.modal:has(.session-form) .modal-body) {
		scrollbar-gutter: stable;
	}

	.category-tabs {
		display: flex;
		gap: 4px;
		border-bottom: 1px solid var(--color-border);
		margin-bottom: 4px;
	}

	.category-tab {
		padding: 6px 12px 8px;
		margin-bottom: -1px;
		font-family: var(--font-sans);
		font-size: 0.8125rem;
		font-weight: 600;
		white-space: nowrap;
		border: none;
		border-bottom: 2px solid transparent;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.category-tab:hover:not(:disabled):not(.active) {
		color: var(--color-text-primary);
	}

	.category-tab.active {
		color: var(--color-accent);
		border-bottom-color: var(--color-accent);
	}

	.protocol-toggle {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(84px, 1fr));
	}

	.columns,
	.column {
		display: contents;
	}

	.columns.wide {
		display: grid;
		grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
		gap: 28px;
		align-items: start;
		margin-top: 4px;
	}

	.columns.wide .column {
		display: flex;
		flex-direction: column;
		gap: 12px;
		min-width: 0;
	}

	.columns.wide .column + .column {
		border-left: 1px solid var(--color-border);
		padding-left: 28px;
	}

	.column-title {
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--color-text-secondary);
		padding-bottom: 6px;
		border-bottom: 1px solid var(--color-border);
	}

	/* Sized to its label first, so a long one ("Remote desktop (RDP)") is
	   whole where there is room, then cut only where there is not. */
	.auth-btn {
		flex: 1 1 auto;
		min-width: 0;
		padding: 6px 10px;
		font-family: var(--font-sans);
		font-size: 0.8125rem;
		font-weight: 500;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		border: none;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition:
			background-color var(--duration-default) var(--ease-default),
			color var(--duration-default) var(--ease-default);
	}

	.auth-btn:hover:not(:disabled):not(.active) {
		color: var(--color-text-primary);
	}

	.auth-btn.active {
		background-color: var(--color-bg-elevated);
		color: var(--color-accent);
		box-shadow: 0 1px 2px rgba(0, 0, 0, 0.25), inset 0 0 0 1px var(--color-border);
	}

	.auth-btn:disabled {
		opacity: 0.4;
		cursor: not-allowed;
	}

	.error-message {
		padding: 8px 12px;
		font-size: 0.8125rem;
		color: var(--color-danger);
		background-color: rgba(255, 69, 58, 0.08);
		border: 1px solid rgba(255, 69, 58, 0.2);
		border-radius: var(--radius-btn);
	}

	.spinner {
		display: inline-block;
		width: 14px;
		height: 14px;
		border: 2px solid var(--color-border);
		border-top-color: #fff;
		border-radius: 50%;
		animation: spin 0.6s linear infinite;
	}

	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}

	.proxy-section {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding-top: 4px;
	}

	.proxy-toggle {
		display: flex;
		align-items: center;
		gap: 8px;
		cursor: pointer;
	}

	.proxy-toggle input[type="checkbox"] {
		width: 14px;
		height: 14px;
		accent-color: var(--color-accent);
		cursor: pointer;
	}

	.proxy-toggle-text {
		font-size: 0.75rem;
		font-weight: 500;
		color: var(--color-text-primary);
	}

	.proxy-fields {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 10px;
		background: var(--color-surface-hover);
		border: 1px solid var(--color-border);
		border-radius: 8px;
	}

	.proxy-type-row {
		display: flex;
		gap: 0;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		overflow: hidden;
	}

	.proxy-type-btn {
		flex: 1;
		padding: 5px 8px;
		font-family: var(--font-sans);
		font-size: 0.6875rem;
		font-weight: 500;
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default), color var(--duration-default) var(--ease-default);
	}

	.proxy-type-btn.active {
		background-color: var(--color-accent-fill);
		color: #fff;
	}

	.proxy-type-btn:not(.active):hover {
		background-color: var(--color-surface-hover);
	}

	.proxy-hint {
		margin: 0;
		font-size: 0.625rem;
		color: var(--color-text-secondary);
		opacity: 0.7;
	}

	.rdp-more summary {
		cursor: pointer;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		padding: 4px 0;
	}

	.rdp-more-body {
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding-top: 8px;
	}

	.via-label {
		display: block;
		margin-bottom: 4px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	/* Dressed as the text fields around it. */
	.spice-ca {
		width: 100%;
		padding: 10px 12px;
		font-family: var(--font-mono);
		font-size: 0.75rem;
		color: var(--color-text-primary);
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		outline: none;
		box-sizing: border-box;
		resize: vertical;
	}

	.via-select {
		width: 100%;
		padding: 12px;
		font-family: var(--font-sans);
		font-size: 0.875rem;
		color: var(--color-text-primary);
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		outline: none;
		box-sizing: border-box;
	}

	.via-select:focus {
		border-color: var(--color-accent);
	}

	.jump-section {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding-top: 4px;
	}

	.jump-toggle {
		display: flex;
		align-items: center;
		gap: 8px;
		cursor: pointer;
	}

	.jump-toggle input {
		width: 14px;
		height: 14px;
		accent-color: var(--color-accent);
	}

	.jump-toggle-text {
		font-size: 0.8125rem;
		font-weight: 500;
		color: var(--color-text-primary);
	}


	.jump-hint {
		margin: 0;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	.jump-hop {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 10px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		background-color: var(--color-surface-hover);
	}

	.jump-hop-header {
		display: flex;
		justify-content: space-between;
		align-items: center;
	}

	.jump-hop-label {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.jump-hop-remove {
		padding: 2px 8px;
		font-family: var(--font-sans);
		font-size: 0.6875rem;
		color: var(--color-danger);
		background: transparent;
		border: 1px solid rgba(255, 69, 58, 0.3);
		border-radius: 4px;
		cursor: pointer;
	}

	.jump-hop-remove:hover:not(:disabled) {
		background-color: rgba(255, 69, 58, 0.08);
	}

	.jump-hop-remove:disabled {
		opacity: 0.4;
		cursor: not-allowed;
	}

	.jump-add-btn {
		padding: 6px 12px;
		font-family: var(--font-sans);
		font-size: 0.75rem;
		font-weight: 500;
		color: var(--color-accent);
		background: transparent;
		border: 1px dashed var(--color-accent);
		border-radius: var(--radius-btn);
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.jump-add-btn:hover:not(:disabled) {
		background-color: rgba(0, 122, 255, 0.08);
	}

	.jump-add-btn:disabled {
		opacity: 0.4;
		cursor: not-allowed;
	}
	.web-fp {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 0.72rem;
		color: var(--color-text-secondary);
	}

	.web-error {
		color: var(--color-danger, #e5484d);
	}
</style>
