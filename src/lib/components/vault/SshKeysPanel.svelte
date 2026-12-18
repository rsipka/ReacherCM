<!--
	SSH keys: every key in the vault, made here or imported, in one place.

	Shown behind the Vault button. Until this existed a key could only be
	imported or removed from a session editor's key picker. Key material never
	reaches this panel: the list carries names, types, fingerprints and public
	keys, and generation, export and moves all happen in Rust.
-->
<script lang="ts">
	import TagMarkers from '#lib/components/tags/TagMarkers.svelte';
	import TagsDialog from '#lib/components/tags/TagsDialog.svelte';
	import { matchesTagQuery, parseTagQuery } from '#lib/sessions/tags.js';
	import { reportTags } from '#lib/state/tags.svelte.js';
	import { onMount } from 'svelte';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { save as saveDialog } from '@tauri-apps/plugin-dialog';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { isMobile } from '#lib/platform.js';
	import { positionMenu } from '#lib/utils/positionMenu.js';
	import { longPress } from '#lib/utils/longPress.js';
	import {
		sshKeyList,
		sshKeySetTags,
		sshKeyDelete,
		sshKeyUpdate,
		sshKeySetScope,
		sshKeyExport,
		sshKeyDevices,
		type KeyDevice,
		type KeyScope,
		type StoredKeyInfo
	} from '#lib/ipc/sshkeys.js';
	import { savedCredentialList, type SavedCredential } from '#lib/ipc/savedCredentials.js';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import ContextMenuBackdrop from '#lib/components/shared/ContextMenuBackdrop.svelte';
	import SshKeyImport from '#lib/components/sessions/SshKeyImport.svelte';
	import SshKeyGenerate from './SshKeyGenerate.svelte';
	import KeyDeviceChooser from './KeyDeviceChooser.svelte';
	import ImmurokKeys from './ImmurokKeys.svelte';
	import SshKeyDeploy from './SshKeyDeploy.svelte';
	import AuthorizedKeysOverview from './AuthorizedKeysOverview.svelte';
	import { faPlus, faFileImport, faServer } from '@fortawesome/free-solid-svg-icons';

	let keys = $state<StoredKeyInfo[]>([]);
	let creds = $state<SavedCredential[]>([]);
	let loading = $state(true);
	let error = $state<string | undefined>();

	let generating = $state(false);
	let immurok = $state(false);
	let importing = $state(false);
	/** The authorized keys of many servers, side by side. */
	let overview = $state(false);
	let renaming = $state<StoredKeyInfo | null>(null);
	let newName = $state('');
	let deleting = $state<StoredKeyInfo | null>(null);
	let exporting = $state<StoredKeyInfo | null>(null);
	let exportPass = $state('');
	let exportRepeat = $state('');
	let busy = $state(false);
	/** The key being put on servers. */
	let deploying = $state<{ key: StoredKeyInfo; mode: 'deploy' | 'remove' | 'rotate' } | null>(null);

	let menu = $state<{ x: number; y: number; key: StoredKeyInfo } | null>(null);
	/** The key whose devices are being changed, and the choice so far. */
	let scoping = $state<StoredKeyInfo | null>(null);
	let scopeChoice = $state<KeyScope>('all');
	let scopeDevices = $state<string[]>([]);
	let deviceNames = $state<KeyDevice[]>([]);
	let sheetMenu = $state(false);

	const desktop = !isMobile();

	async function load(): Promise<void> {
		try {
			[keys, creds, deviceNames] = await Promise.all([sshKeyList(), savedCredentialList().catch(() => []), sshKeyDevices().catch(() => [])]);
			error = undefined;
		} catch (e) {
			error = String(e);
		} finally {
			loading = false;
		}
	}

	onMount(() => {
		void load();
		// Settings > Tags renamed or removed a tag on keys.
		const reload = () => void load();
		window.addEventListener('reach:ssh-keys-changed', reload);
		return () => window.removeEventListener('reach:ssh-keys-changed', reload);
	});

	// ---- Tags and search ---------------------------------------------------------
	let search = $state('');
	let tagQuery = $derived(parseTagQuery(search));
	let shownKeys = $derived(keys.filter((k) => {
		if (!matchesTagQuery(tagQuery, k.tags)) return false;
		const q = tagQuery.text.toLowerCase();
		return !q || [k.name, k.algo ?? '', k.fingerprint ?? '', ...(k.tags ?? [])].some((x) => x.toLowerCase().includes(q));
	}));
	$effect(() => reportTags('keys', keys.map((k) => k.tags ?? [])));

	let tagging = $state<StoredKeyInfo | null>(null);
	async function saveKeyTags(tags: string[]): Promise<void> {
		if (!tagging) return;
		try {
			await sshKeySetTags(tagging.id, tags);
			tagging = null;
			await load();
		} catch (e) {
			error = String(e);
		}
	}

	/** Credentials that log in with this key. */
	function usedBy(key: StoredKeyInfo): SavedCredential[] {
		return creds.filter((c) => c.auth_method.type === 'Key' && c.auth_method.key_id === key.id);
	}

	function openMenu(e: MouseEvent, key: StoredKeyInfo): void {
		e.preventDefault();
		e.stopPropagation();
		sheetMenu = isMobile() && window.innerWidth < 640;
		menu = { x: e.clientX, y: e.clientY, key };
	}

	function fromMenu(action: () => void | Promise<void>): void {
		const run = action();
		menu = null;
		if (run) void run;
	}

	async function copyPublic(key: StoredKeyInfo): Promise<void> {
		if (!key.publicKey) {
			addToast(t('sshkeys.no_public'), 'warning');
			return;
		}
		await writeText(key.publicKey);
		addToast(t('sshkeys.public_copied'), 'success');
	}

	async function rename(): Promise<void> {
		if (!renaming || !newName.trim()) return;
		busy = true;
		try {
			await sshKeyUpdate({ id: renaming.id, name: newName.trim() });
			renaming = null;
			await load();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
		}
	}

	function openScope(key: StoredKeyInfo): void {
		scoping = key;
		scopeChoice = key.scope;
		scopeDevices = [...key.devices];
	}

	async function saveScope(): Promise<void> {
		const key = scoping;
		if (!key) return;
		busy = true;
		try {
			await sshKeySetScope(key.id, scopeChoice, scopeChoice === 'selected' ? scopeDevices : undefined);
			// Taking a key away from devices that had it: they may keep a copy.
			const narrowed =
				(key.scope === 'all' && scopeChoice !== 'all') ||
				(key.scope === 'selected' && scopeChoice === 'selected' && key.devices.some((d) => !scopeDevices.includes(d))) ||
				(key.scope === 'selected' && scopeChoice === 'device');
			addToast(t(narrowed ? 'sshkeys.scope_saved_narrowed' : 'sshkeys.scope_saved', { name: key.name }), narrowed ? 'warning' : 'success');
			scoping = null;
			await load();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
		}
	}

	function deviceSummary(key: StoredKeyInfo): string {
		if (key.scope === 'all') return t('sshkeys.chip_all');
		if (key.scope === 'device') return t('sshkeys.chip_device');
		const names = key.devices.map((id) => deviceNames.find((d) => d.deviceId === id)?.label ?? t('sshkeys.unknown_device'));
		return names.length <= 2 ? names.join(', ') : t('sshkeys.chip_devices', { count: String(names.length) });
	}

	async function exportPublic(key: StoredKeyInfo): Promise<void> {
		const path = await saveDialog({ defaultPath: `${fileName(key)}.pub` });
		if (!path) return;
		try {
			await sshKeyExport({ id: key.id, path, private: false });
			addToast(t('sshkeys.exported'), 'success');
		} catch (e) {
			addToast(String(e), 'error');
		}
	}

	async function exportPrivate(): Promise<void> {
		const key = exporting;
		if (!key || !exportPass || exportPass !== exportRepeat) return;
		const path = await saveDialog({ defaultPath: fileName(key) });
		if (!path) return;
		busy = true;
		try {
			await sshKeyExport({ id: key.id, path, private: true, passphrase: exportPass });
			addToast(t('sshkeys.exported'), 'success');
			exporting = null;
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
			exportPass = '';
			exportRepeat = '';
		}
	}

	function fileName(key: StoredKeyInfo): string {
		const base = key.name.replace(/[^A-Za-z0-9._-]+/g, '_').replace(/^_+|_+$/g, '');
		return base || (key.algo === 'ssh-rsa' ? 'id_rsa' : 'id_ed25519');
	}

	async function remove(): Promise<void> {
		if (!deleting) return;
		busy = true;
		try {
			await sshKeyDelete(deleting.id);
			deleting = null;
			await load();
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			busy = false;
		}
	}

	function algoLabel(key: StoredKeyInfo): string {
		switch (key.algo) {
			case 'ssh-ed25519':
				return 'Ed25519';
			case 'ssh-rsa':
				return 'RSA';
			case null:
				return t('sshkeys.algo_unknown');
			default:
				return key.algo.replace(/^ecdsa-sha2-/, 'ECDSA ').replace(/^ssh-/, '');
		}
	}

	function shortFingerprint(fp: string | null): string {
		if (!fp) return '';
		return fp.length > 22 ? `${fp.slice(0, 19)}…` : fp;
	}
</script>

<div class="keys-panel">
	<div class="head">
		<p class="intro">{t('sshkeys.intro')}</p>
		{#if desktop && typeof navigator !== 'undefined' && navigator.platform.startsWith('Linux')}
			<Button size="sm" onclick={() => (immurok = true)}>Immurok</Button>
		{/if}
		<button class="add-btn" title={t('sshkeys.overview_open')} aria-label={t('sshkeys.overview_open')} onclick={() => (overview = true)}>
			<FaIcon icon={faServer} size={13} />
		</button>
		<button class="add-btn" title={t('sshkeys.import')} aria-label={t('sshkeys.import')} onclick={() => (importing = true)}>
			<FaIcon icon={faFileImport} size={13} />
		</button>
		<button class="add-btn" title={t('sshkeys.generate')} aria-label={t('sshkeys.generate')} onclick={() => (generating = true)}>
			<FaIcon icon={faPlus} size={13} />
		</button>
	</div>

	{#if keys.length > 0}
		<input class="key-search" type="search" bind:value={search} placeholder={t('tags.search_keys')} aria-label={t('tags.search_keys')} />
	{/if}

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if loading}
		<div class="empty"><span>…</span></div>
	{:else if keys.length === 0}
		<div class="empty-box">
			<p class="empty">{t('sshkeys.none')}</p>
			<Button variant="primary" size="sm" onclick={() => (generating = true)}>{t('sshkeys.generate')}</Button>
		</div>
	{:else}
		<div class="scroll">
			{#each shownKeys as key (key.id)}
				{@const used = usedBy(key).length}
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div class="row" class:unavailable={!key.available} oncontextmenu={(e) => openMenu(e, key)} use:longPress>
					<button class="main" onclick={(e) => openMenu(e, key)} title={key.fingerprint ?? ''}>
						<span class="name-row"><span class="name">{key.name}</span><TagMarkers tags={key.tags} /></span>
						<span class="detail">
							{algoLabel(key)} · <span class="mono">{shortFingerprint(key.fingerprint)}</span>
						</span>
						<span class="chips">
							<span class="chip" class:device={key.scope !== 'all'} title={deviceSummary(key)}>{deviceSummary(key)}</span>
							{#if !key.available}<span class="chip unavailable">{t('sshkeys.chip_not_here')}</span>{/if}
							{#if key.origin === 'generated'}<span class="chip">{t('sshkeys.chip_generated')}</span>{/if}
							{#if key.encrypted && !key.hasPassphrase}<span class="chip">{t('sshkeys.chip_asks')}</span>{/if}
							{#if used > 0}<span class="usage">{t('sshkeys.used_by', { count: String(used) })}</span>{/if}
						</span>
					</button>
					<button class="row-more" title={t('credential.more')} aria-label={t('credential.more')} onclick={(e) => openMenu(e, key)}>⋯</button>
				</div>
			{/each}
		</div>
	{/if}
</div>

{#if tagging}
	<TagsDialog open name={tagging.name} tags={tagging.tags ?? []} onclose={() => (tagging = null)} onsave={saveKeyTags} />
{/if}

{#if menu}
	{@const key = menu.key}
	<ContextMenuBackdrop onclose={() => (menu = null)} />
	<div class="context-menu" class:pop-in={!sheetMenu} class:context-sheet={sheetMenu} role="menu" use:positionMenu={{ x: menu?.x ?? 0, y: menu?.y ?? 0 }}>
		{#if sheetMenu}<div class="context-sheet-title">{key.name}</div>{/if}
		<button class="context-item" role="menuitem" disabled={!key.available || !key.publicKey} onclick={() => fromMenu(() => { deploying = { key, mode: 'deploy' }; })}>{t('sshkeys.deploy_menu')}</button>
		<button class="context-item" role="menuitem" disabled={!key.publicKey} onclick={() => fromMenu(() => { deploying = { key, mode: 'rotate' }; })}>{t('sshkeys.rotate_menu')}</button>
		<button class="context-item" role="menuitem" disabled={!key.publicKey} onclick={() => fromMenu(() => { deploying = { key, mode: 'remove' }; })}>{t('sshkeys.remove_menu')}</button>
		<div class="context-sep"></div>
		<button class="context-item" role="menuitem" onclick={() => fromMenu(() => copyPublic(key))}>{t('sshkeys.copy_public')}</button>
		<button class="context-item" role="menuitem" onclick={() => fromMenu(() => { renaming = key; newName = key.name; })}>{t('sshkeys.rename')}</button>
		<button class="context-item" role="menuitem" onclick={() => fromMenu(() => { tagging = key; })}>{t('tags.edit')}</button>
		<button class="context-item" role="menuitem" disabled={!key.available} onclick={() => fromMenu(() => openScope(key))}>{t('sshkeys.devices_menu')}</button>
		{#if desktop}
			<div class="context-sep"></div>
			<button class="context-item" role="menuitem" onclick={() => fromMenu(() => exportPublic(key))}>{t('sshkeys.export_public')}</button>
			<button class="context-item" role="menuitem" disabled={!key.available} onclick={() => fromMenu(() => { exporting = key; exportPass = ''; exportRepeat = ''; })}>{t('sshkeys.export_private')}</button>
		{/if}
		<div class="context-sep"></div>
		<button class="context-item context-danger" role="menuitem" onclick={() => fromMenu(() => { deleting = key; })}>{t('common.delete')}</button>
	</div>
{/if}

{#if immurok}
	<ImmurokKeys onclose={() => (immurok = false)} />
{/if}

{#if generating}
	<SshKeyGenerate onclose={() => (generating = false)} ongenerated={() => void load()} />
{/if}

{#if overview}
	<AuthorizedKeysOverview onclose={() => (overview = false)} />
{/if}

{#if deploying}
	<SshKeyDeploy key={deploying.key} mode={deploying.mode} onclose={() => (deploying = null)} />
{/if}

{#if importing}
	<SshKeyImport onclose={() => (importing = false)} onimported={() => void load()} />
{/if}

<Modal open={scoping !== null} onclose={() => (scoping = null)} title={t('sshkeys.devices_title', { name: scoping?.name ?? '' })} maxWidth="440px">
	{#if scoping}
		<KeyDeviceChooser bind:scope={scopeChoice} bind:selected={scopeDevices} disabled={busy} />
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (scoping = null)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={busy || (scopeChoice === 'selected' && scopeDevices.length === 0)} onclick={() => void saveScope()}>{t('common.save')}</Button>
	{/snippet}
</Modal>

<Modal open={renaming !== null} onclose={() => (renaming = null)} title={t('sshkeys.rename')} maxWidth="380px">
	<form onsubmit={(e) => { e.preventDefault(); void rename(); }}>
		<Input label={t('sshkeys.name')} bind:value={newName} disabled={busy} />
	</form>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (renaming = null)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={!newName.trim() || busy} onclick={() => void rename()}>{t('common.save')}</Button>
	{/snippet}
</Modal>

<Modal open={exporting !== null} onclose={() => (exporting = null)} title={t('sshkeys.export_private')} maxWidth="420px">
	<div class="form">
		<p class="intro">{t('sshkeys.export_private_explain')}</p>
		<Input label={t('sshkeys.export_passphrase')} type="password" bind:value={exportPass} disabled={busy} autocomplete="new-password" />
		<Input label={t('sshkeys.passphrase_repeat')} type="password" bind:value={exportRepeat} disabled={busy} autocomplete="new-password" />
		{#if exportRepeat && exportRepeat !== exportPass}<p class="error">{t('sshkeys.passphrase_mismatch')}</p>{/if}
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (exporting = null)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={!exportPass || exportPass !== exportRepeat || busy} onclick={() => void exportPrivate()}>{t('sshkeys.export_save')}</Button>
	{/snippet}
</Modal>

<Modal open={deleting !== null} onclose={() => (deleting = null)} title={t('sshkeys.delete_title', { name: deleting?.name ?? '' })} maxWidth="420px">
	{#if deleting}
		{@const used = usedBy(deleting)}
		<p class="intro">{t(deleting.scope === 'device' ? 'sshkeys.delete_explain_device' : 'sshkeys.delete_explain')}</p>
		{#if used.length > 0}
			<p class="error">{t('sshkeys.delete_used', { names: used.map((c) => c.name).join(', ') })}</p>
		{/if}
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (deleting = null)}>{t('common.cancel')}</Button>
		<Button variant="danger" disabled={busy} onclick={() => void remove()}>{t('common.delete')}</Button>
	{/snippet}
</Modal>

<style>
	.key-search {
		margin: 0 0 8px;
		padding: 5px 8px;
		font: inherit;
		font-size: var(--text-xs);
		color: var(--color-text-primary);
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: 6px;
	}

	.name-row {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		max-width: 100%;
	}

	.keys-panel {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-height: 0;
		height: 100%;
		padding: 4px 0 8px;
	}

	.head {
		display: flex;
		align-items: flex-start;
		gap: 6px;
	}

	.intro {
		flex: 1;
		margin: 0;
		font-size: var(--text-2xs);
		color: var(--color-text-secondary);
		line-height: 1.4;
	}

	.add-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 30px;
		height: 30px;
		flex-shrink: 0;
		padding: 0;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		background: transparent;
		color: var(--color-accent);
		cursor: pointer;
	}

	.add-btn:hover {
		background-color: rgba(0, 122, 255, 0.1);
	}

	.scroll {
		display: flex;
		flex-direction: column;
		gap: 2px;
		overflow-y: auto;
		min-height: 0;
	}

	.row {
		display: flex;
		align-items: stretch;
		border-radius: 6px;
	}

	.row:hover {
		background-color: var(--color-surface-hover);
	}

	.main {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 2px;
		flex: 1;
		min-width: 0;
		padding: 6px 8px;
		border: none;
		background: transparent;
		text-align: left;
		cursor: pointer;
		font-family: inherit;
	}

	.name {
		font-size: var(--text-sm);
		font-weight: 500;
		color: var(--color-text-primary);
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.detail,
	.usage {
		font-size: var(--text-2xs);
		color: var(--color-text-secondary);
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}

	.chips {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
	}

	.chip {
		padding: 0 6px;
		border-radius: 8px;
		border: 1px solid var(--color-border);
		font-size: var(--text-2xs);
		line-height: 16px;
		color: var(--color-text-secondary);
	}

	.chip.device {
		border-color: var(--color-accent);
		color: var(--color-accent);
		max-width: 180px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.chip.unavailable {
		border-color: var(--color-warning, #d97706);
		color: var(--color-warning, #d97706);
	}

	.row.unavailable .name {
		color: var(--color-text-secondary);
	}

	.row-more {
		flex-shrink: 0;
		width: 26px;
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		font-size: 14px;
		cursor: pointer;
		opacity: 0;
	}

	.row:hover .row-more,
	.row-more:focus-visible {
		opacity: 1;
	}

	@media (hover: none) {
		.row-more {
			opacity: 1;
		}
	}

	.empty-box {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
	}

	.empty {
		margin: 0;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	.form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.error {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-danger);
	}

	.context-menu {
		position: fixed;
		min-width: 180px;
		max-width: 280px;
		padding: 4px 0;
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border);
		border-radius: 8px;
		box-shadow: var(--shadow-elevated);
		z-index: 1000;
	}

	.context-menu.context-sheet {
		left: 0 !important;
		right: 0;
		top: auto !important;
		bottom: 0;
		min-width: 0;
		max-width: none;
		max-height: 55dvh;
		overflow-y: auto;
		padding: 6px max(4px, var(--safe-right)) max(10px, var(--safe-bottom)) max(4px, var(--safe-left));
		border-width: 1px 0 0;
		border-radius: 14px 14px 0 0;
	}

	.context-sheet-title {
		padding: 6px 12px 5px;
		font-size: var(--text-sm);
		font-weight: 600;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		border-bottom: 1px solid var(--color-border);
		margin-bottom: 4px;
	}

	.context-item {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 12px;
		border: none;
		background: transparent;
		color: var(--color-text-primary);
		font-size: var(--text-sm);
		text-align: left;
		cursor: pointer;
	}

	.context-sheet .context-item {
		min-height: 38px;
	}

	.context-item:hover,
	.context-item:focus-visible {
		background-color: var(--color-surface-hover);
	}

	.context-item:disabled {
		opacity: 0.45;
		cursor: default;
		background: transparent;
	}

	.context-danger {
		color: var(--color-danger, #ef4444);
	}

	.context-sep {
		height: 1px;
		margin: 4px 0;
		background-color: var(--color-border);
	}
</style>
