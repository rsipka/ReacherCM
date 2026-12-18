<!--
	One vault's other items, as the app keeps them: saved credentials, SSH
	keys (the personal vault's), the Trash and how its tags look. Changes go
	through `onwrite` (lib/edit.ts), which seals them in the browser.
-->
<script lang="ts">
	import { untrack } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import TagMarker from '#lib/components/tags/TagMarker.svelte';
	import { folderColors } from '#lib/data/palette.js';
	import { TAG_SHAPES, tagKey, type TagShape } from '#lib/sessions/tags.js';
	import {
		EditError,
		baseWithout,
		credentialChange,
		deleteChange,
		deleteCredentialChanges,
		newId,
		restoreChange,
		tagStylesChange,
		withPassword,
		type Change
	} from './lib/edit';
	import type { Trashed, VaultView } from './lib/vault';
	import { vaultLabel, type VaultTab as Tab } from './lib/tree';
	import PasswordHistory from './PasswordHistory.svelte';
	import { isAgentKeyRef } from '../../src/lib/sessions/agent-key-ref';

	interface Props {
		vault: VaultView;
		tab: Tab;
		/** Every opened vault, to switch to another from the heading. */
		vaults?: VaultView[];
		onvault?: (id: string) => void;
		/** Open straight on a credential's form: its id, or null for a new one. */
		edit?: string | null;
		/** A new credential's folder (the Credentials list's). */
		folderId?: string | null;
		/** `base`: the vault as read when the change was started. */
		onwrite: (changes: Change[], base: VaultView) => Promise<void>;
		onclose: () => void;
	}
	let { vault, tab = $bindable(), vaults = [], onvault, edit, folderId = null, onwrite, onclose }: Props = $props();

	/** The vaults the heading can switch to (SSH keys: the personal one only). */
	const choices = $derived(vaults.filter((v) => !v.error && (tab !== 'keys' || v.personal)));

	const writable = $derived(!!vault.source && !vault.readOnly && !vault.error);
	let busy = $state(false);
	let error = $state('');

	async function run(changes: Change[], base: VaultView = vault) {
		error = '';
		busy = true;
		try {
			await onwrite(changes, base);
			return true;
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
			if (e instanceof EditError && e.key === 'web.edit_conflict') {
				// Another device changed it: start again from the copy read now.
				editing = null;
				looks = currentLooks();
				looksBase = vault;
				looksChanged = false;
			}
			return false;
		} finally {
			busy = false;
		}
	}

	// ---- Saved credentials ----

	const credentials = $derived(
		[...vault.credentials.values()].filter((c) => typeof c.id === 'string').sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }))
	);
	/** The credential being edited: its stored form, or {} for a new one. */
	let editing = $state<Record<string, any> | null>(null);
	/** The vault as read when the credential editor opened. */
	let editingBase: VaultView = untrack(() => vault);
	let cName = $state('');
	let cUser = $state('');
	let cDomain = $state('');
	let cPassword = $state('');
	/** '' a password; else an imported key's id. */
	let cKey = $state('');
	/** The Credentials list folder it is filed in ('' the top). */
	let cFolder = $state('');
	const folderChoices = $derived.by(() => {
		const all = vault.credentialFolders ?? [];
		const byId = new Map(all.map((f) => [f.id, f]));
		return all
			.map((f) => {
				const names: string[] = [];
				const seen = new Set<string>();
				let c: typeof f | undefined = f;
				while (c && !seen.has(c.id)) {
					seen.add(c.id);
					names.unshift(c.name);
					c = c.parent_id ? byId.get(c.parent_id) : undefined;
				}
				return { id: f.id, path: names.join(' / ') };
			})
			.sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	});

	function editCredential(c: Record<string, any> | null) {
		editing = c ? $state.snapshot(c) : {};
		editingBase = vault;
		cName = c?.name ?? '';
		cUser = c?.username ?? '';
		cDomain = c?.domain ?? '';
		cPassword = '';
		cKey = c?.auth_method?.type === 'Key' ? (c.auth_method.key_id ?? '@kept') : '';
		const known = (id: unknown) => typeof id === 'string' && (vault.credentialFolders ?? []).some((f) => f.id === id);
		cFolder = c ? (known(c.folder_id) ? c.folder_id : '') : known(folderId) ? (folderId as string) : '';
	}

	// Opened from the Credentials list: straight to that credential's form.
	let started = false;
	$effect(() => {
		if (started || edit === undefined) return;
		started = true;
		if (edit === null) {
			if (writable) editCredential(null);
			return;
		}
		const c = vault.credentials.get(edit);
		if (c && writable) editCredential(c);
	});

	async function saveCredential(event: SubmitEvent) {
		event.preventDefault();
		if (!editing) return;
		if (!cName.trim() || !cUser.trim()) {
			error = t('web.cred_required');
			return;
		}
		const fresh = !editing.id;
		let out: Record<string, any> = { ...editing, name: cName.trim(), username: cUser.trim() };
		if (fresh) {
			out.id = newId();
			if (!vault.personal) out.vault_id = vault.id;
		}
		if (cDomain.trim()) out.domain = cDomain.trim();
		else delete out.domain;
		if (cFolder) out.folder_id = cFolder;
		else if (!editing.folder_id || (vault.credentialFolders ?? []).some((f) => f.id === editing!.folder_id)) delete out.folder_id;
		if (cKey === '@kept' || isAgentKeyRef(editing.auth_method?.key_id)) {
			// A key the browser can't show (a file or a passphrase kept
			// elsewhere): left as it is.
		} else if (cKey) {
			const before = editing.auth_method?.type === 'Key' ? editing.auth_method : {};
			out.auth_method = { type: 'Key', key_id: cKey, ...(before.key_id === cKey && before.passphrase ? { passphrase: before.passphrase } : {}) };
		} else {
			out = withPassword(out, cPassword, fresh, true);
		}
		const recordId = fresh ? out.id : (vault.credentialRecords?.get(out.id) ?? out.id);
		if (await run([credentialChange(out, recordId)], editingBase)) editing = null;
	}

	/** Clear history: written straight away, as in the app; the form keeps
	 *  what was typed. */
	async function clearCredentialHistory() {
		if (!editing?.id) return;
		const stored = vault.credentials.get(editing.id);
		if (stored) {
			const out = $state.snapshot(stored) as Record<string, any>;
			delete out.password_history;
			const recordId = vault.credentialRecords?.get(out.id) ?? out.id;
			if (!(await run([credentialChange(out, recordId)]))) throw new Error(error);
			// The form's later Save merges from a copy without the history.
			editingBase = baseWithout(editingBase, recordId, 'password_history');
		}
		if (editing) delete editing.password_history;
	}

	async function deleteCredential(c: Record<string, any>) {
		const using = vault.sessions.filter((s) => s.raw.credential_id === c.id).length;
		if (!confirm(t('web.cred_delete_confirm', { name: c.name, count: using }))) return;
		await run(deleteCredentialChanges(vault, c.id));
	}

	// ---- SSH keys (the personal vault's) ----

	let keyName = $state('');
	let keyText = $state('');
	let keyPassphrase = $state('');
	let importing = $state(false);
	let copied = $state('');

	async function importKey(event: SubmitEvent) {
		event.preventDefault();
		const material = keyText.trim();
		if (!keyName.trim() || !/^-----BEGIN [A-Z ]*PRIVATE KEY-----/.test(material)) {
			error = t('web.keys_invalid');
			return;
		}
		const id = newId();
		// As the app stores it (camelCase), or the app cannot read it.
		const data: Record<string, any> = { privateKey: material.endsWith('\n') ? material : `${material}\n`, origin: 'imported' };
		if (keyPassphrase) data.passphrase = keyPassphrase;
		if (await run([{ id, name: keyName.trim(), category: 'ssh_key', data: JSON.stringify(data) }])) {
			importing = false;
			keyName = keyText = keyPassphrase = '';
		}
	}

	async function deleteKey(k: { recordId: string; name: string; id: string }) {
		const using = vault.sessions.filter((s) => s.raw.auth_method?.key_id === k.id).length + credentials.filter((c) => c.auth_method?.key_id === k.id).length;
		if (!confirm(t('web.keys_delete_confirm', { name: k.name, count: using }))) return;
		await run([deleteChange(k.recordId)]);
	}

	async function copyPublic(k: { id: string; public_key?: string }) {
		if (!k.public_key) return;
		await navigator.clipboard?.writeText(k.public_key).catch(() => undefined);
		copied = k.id;
		setTimeout(() => copied === k.id && (copied = ''), 1500);
	}

	// ---- Trash ----

	const DAY = 24 * 60 * 60;

	function restoreTo(x: Trashed): string | null {
		const id = x.raw.folder_id;
		return typeof id === 'string' && vault.folders.some((f) => f.id === id) ? id : null;
	}

	async function restore(x: Trashed) {
		await run([restoreChange($state.snapshot(x.raw), x.recordId, restoreTo(x))]);
	}

	async function purge(list: Trashed[]) {
		if (!list.length) return;
		const ask = list.length === 1 ? t('web.trash_delete_confirm', { name: list[0].name }) : t('web.trash_empty_confirm', { count: list.length });
		if (!confirm(ask)) return;
		await run(list.map((x) => deleteChange(x.recordId)));
	}

	function daysLeft(x: Trashed): number {
		return Math.max(0, Math.ceil((x.at + 30 * DAY - Date.now() / 1000) / DAY));
	}

	// ---- Tag looks ----

	interface Look {
		name: string;
		shape: TagShape;
		color: string | null;
	}

	function currentLooks(): Look[] {
		const looks: Look[] = vault.tagStyles.map((s) => ({ name: s.name, shape: s.shape, color: s.color ?? null }));
		const seen = new Set(looks.map((l) => tagKey(l.name)));
		const used = [...vault.sessions.flatMap((s) => s.tags), ...credentials.flatMap((c) => (Array.isArray(c.tags) ? c.tags : []))];
		for (const tag of used.sort((a, b) => a.localeCompare(b))) {
			if (seen.has(tagKey(tag))) continue;
			seen.add(tagKey(tag));
			looks.push({ name: tag, shape: 'none', color: null });
		}
		return looks;
	}

	let looks = $state<Look[]>(currentLooks());
	/** The vault as read when `looks` were taken from it. */
	let looksBase: VaultView = untrack(() => vault);
	let looksChanged = $state(false);

	function setLook(i: number, change: Partial<Look>) {
		looks[i] = { ...looks[i], ...change };
		if (change.color !== undefined && looks[i].shape === 'none') looks[i].shape = 'circle';
		looksChanged = true;
	}

	async function saveLooks() {
		// Unstyled tags are not stored, as in the app.
		const styles = looks.filter((l) => l.shape !== 'none' || l.color).map((l) => ({ name: l.name, shape: l.shape, color: l.color }));
		if (await run([tagStylesChange(looksBase, styles)], looksBase)) {
			looksChanged = false;
			looksBase = vault;
		}
	}

	$effect(() => {
		// A newer copy of the vault (after a save) shows its looks.
		void vault.tagStyles;
		if (!looksChanged) looks = currentLooks();
	});
</script>

<div class="panel card">
	<div class="head">
		{#if choices.length > 1 && onvault}
			<select class="pick" aria-label={t('web.vault_unnamed')} value={vault.id} onchange={(e) => { editing = null; onvault((e.currentTarget as HTMLSelectElement).value); }}>
				{#each choices as v (v.id)}
					<option value={v.id}>{vaultLabel(v)}{v.organization ? ` · ${v.organization}` : ''}</option>
				{/each}
			</select>
		{:else}
			<h2>{vaultLabel(vault)}{vault.organization ? ` · ${vault.organization}` : ''}</h2>
		{/if}
		<button onclick={onclose} aria-label={t('web.close_tab')} title={t('web.close_tab')}>×</button>
	</div>
	<nav class="tabs">
		<button class:on={tab === 'credentials'} onclick={() => (tab = 'credentials')}>{t('web.vault_credentials')} ({credentials.length})</button>
		{#if vault.personal}
			<button class:on={tab === 'keys'} onclick={() => (tab = 'keys')}>{t('web.vault_keys')} ({vault.sshKeys?.length ?? 0})</button>
		{/if}
		<button class:on={tab === 'trash'} onclick={() => (tab = 'trash')}>{t('web.vault_trash')} ({vault.trash?.length ?? 0})</button>
		<button class:on={tab === 'tags'} onclick={() => (tab = 'tags')}>{t('web.vault_tags')}</button>
	</nav>
	{#if error}<p class="error" role="alert">{error}</p>{/if}

	{#if tab === 'credentials'}
		{#if editing}
			<form class="form" onsubmit={saveCredential}>
				<label><span>{t('web.edit_name')}</span><input bind:value={cName} /></label>
				<label><span>{t('web.edit_username')}</span><input bind:value={cUser} autocomplete="off" data-1p-ignore spellcheck="false" /></label>
				<label><span>{t('web.edit_domain')}</span><input bind:value={cDomain} autocomplete="off" spellcheck="false" /></label>
				{#if folderChoices.length}
					<label>
						<span>{t('credential.folder')}</span>
						<select bind:value={cFolder}>
							<option value="">{t('credential.folder_top')}</option>
							{#each folderChoices as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
						</select>
					</label>
				{/if}
				{#if isAgentKeyRef(editing.auth_method?.key_id)}
					<p class="sub">{t('web.ssh_pinned_desktop')}</p>
				{:else}
					<label>
						<span>{t('web.cred_login')}</span>
						<select bind:value={cKey}>
							<option value="">{t('web.edit_password')}</option>
							{#if cKey === '@kept'}<option value="@kept">{t('web.cred_key_kept')}</option>{/if}
							{#each vault.personal ? (vault.sshKeys ?? []) : [] as k (k.id)}<option value={k.id}>{t('web.cred_key', { name: k.name })}</option>{/each}
							<option value="@default">{t('web.cred_default_key')}</option>
							{#if cKey && !['@kept', '@default'].includes(cKey) && !(vault.sshKeys ?? []).some((k) => k.id === cKey)}
								<option value={cKey}>{t('web.cred_key_missing')}</option>
							{/if}
						</select>
					</label>
					{#if cKey === ''}
						<label>
							<span>{t('web.edit_password')}</span>
							<input
								type="password"
								bind:value={cPassword}
								autocomplete="off"
								data-1p-ignore
								placeholder={editing.auth_method?.type === 'Password' && editing.auth_method.password ? t('web.edit_password_keep') : ''}
							/>
						</label>
						{#if editing.id && Array.isArray(editing.password_history) && editing.password_history.length}
							<PasswordHistory entries={editing.password_history} onuse={(p) => (cPassword = p)} onclear={clearCredentialHistory} disabled={busy} />
						{/if}
					{/if}
				{/if}
				<div class="row">
					<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
					<button type="button" onclick={() => (editing = null)} disabled={busy}>{t('web.cancel')}</button>
				</div>
			</form>
		{:else}
			{#if writable}<button class="add" onclick={() => editCredential(null)}>{t('web.cred_new')}</button>{/if}
			{#if credentials.length === 0}<p class="muted">{t('web.cred_none')}</p>{/if}
			<ul>
				{#each credentials as c (c.id)}
					<li>
						<span class="text">
							<span class="name">{c.name}</span>
							<span class="sub">{c.domain ? `${c.domain}\\` : ''}{c.username} · {c.auth_method?.type === 'Key' ? t('web.cred_uses_key') : t('web.cred_uses_password')}</span>
						</span>
						{#if writable}
							<button onclick={() => editCredential(c)} disabled={busy}>{t('web.edit_session')}</button>
							<button class="danger" onclick={() => deleteCredential(c)} disabled={busy}>{t('web.cred_delete')}</button>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	{:else if tab === 'keys'}
		<p class="muted small">{t('web.keys_note')}</p>
		{#if importing}
			<form class="form" onsubmit={importKey}>
				<label><span>{t('web.edit_name')}</span><input bind:value={keyName} /></label>
				<label><span>{t('web.keys_private')}</span><textarea rows="6" bind:value={keyText} spellcheck="false" placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"></textarea></label>
				<label><span>{t('web.keys_passphrase')}</span><input type="password" bind:value={keyPassphrase} autocomplete="off" data-1p-ignore /></label>
				<div class="row">
					<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
					<button type="button" onclick={() => (importing = false)} disabled={busy}>{t('web.cancel')}</button>
				</div>
			</form>
		{:else}
			{#if writable}<button class="add" onclick={() => (importing = true)}>{t('web.keys_import')}</button>{/if}
			{#if !(vault.sshKeys?.length)}<p class="muted">{t('web.keys_none')}</p>{/if}
			<ul>
				{#each vault.sshKeys ?? [] as k (k.id)}
					<li>
						<span class="text">
							<span class="name">{k.name}{vault.defaultKey === k.id ? ` · ${t('web.keys_default')}` : ''}</span>
							<span class="sub mono">{k.public_key ? k.public_key.split(' ').slice(0, 2).join(' ').slice(0, 60) + '…' : ''}</span>
						</span>
						{#if k.public_key}
							<button onclick={() => copyPublic(k)}>{copied === k.id ? t('web.keys_copied') : t('web.keys_copy_public')}</button>
						{/if}
						{#if writable}<button class="danger" onclick={() => deleteKey(k)} disabled={busy}>{t('web.cred_delete')}</button>{/if}
					</li>
				{/each}
			</ul>
		{/if}
	{:else if tab === 'trash'}
		<p class="muted small">{t('web.trash_note')}</p>
		{#if writable && vault.trash?.length}<button class="add danger" onclick={() => purge(vault.trash ?? [])} disabled={busy}>{t('web.trash_empty')}</button>{/if}
		{#if !(vault.trash?.length)}<p class="muted">{t('web.trash_none')}</p>{/if}
		<ul>
			{#each vault.trash ?? [] as x (x.recordId)}
				<li>
					<span class="text">
						<span class="name">{x.name}</span>
						<span class="sub">{x.host}{x.folderPath ? ` · ${x.folderPath}` : ''} · {t('web.trash_days_left', { count: daysLeft(x) })}</span>
					</span>
					{#if writable}
						<button onclick={() => restore(x)} disabled={busy}>{t('web.trash_restore')}</button>
						<button class="danger" onclick={() => purge([x])} disabled={busy}>{t('web.cred_delete')}</button>
					{/if}
				</li>
			{/each}
		</ul>
	{:else}
		<p class="muted small">{t('web.tags_note')}</p>
		{#if looks.length === 0}<p class="muted">{t('web.tags_none')}</p>{/if}
		<ul>
			{#each looks as look, i (look.name)}
				<li>
					<span class="marker">{#if look.shape !== 'none'}<TagMarker shape={look.shape} color={look.color} size={12} />{/if}</span>
					<span class="text"><span class="name">{look.name}</span></span>
					<select value={look.shape} onchange={(e) => setLook(i, { shape: e.currentTarget.value as TagShape })} disabled={!writable} aria-label={t('web.tags_shape')}>
						{#each TAG_SHAPES as s (s)}<option value={s}>{t(`web.tags_shape_${s}`)}</option>{/each}
					</select>
					<select value={look.color ?? ''} onchange={(e) => setLook(i, { color: e.currentTarget.value || null })} disabled={!writable} aria-label={t('web.tags_color')}>
						<option value="">{t('web.tags_color_default')}</option>
						{#each folderColors as c (c.key)}<option value={c.key}>{c.key}</option>{/each}
						{#if look.color && !folderColors.some((c) => c.key === look.color)}<option value={look.color}>{look.color}</option>{/if}
					</select>
				</li>
			{/each}
		</ul>
		{#if writable && looksChanged}
			<div class="row">
				<button class="primary" onclick={saveLooks} disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
				<button onclick={() => ((looksChanged = false), (looks = currentLooks()))} disabled={busy}>{t('web.cancel')}</button>
			</div>
		{/if}
	{/if}
</div>

<style>
	.panel {
		align-items: stretch;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.head .pick {
		flex: 1;
		font-size: 15px;
		font-weight: 600;
	}
	.head h2 {
		flex: 1;
		margin: 0;
		font-size: 16px;
	}
	.head button {
		border: none;
		background: none;
		font-size: 20px;
		padding: 0 6px;
	}
	.tabs {
		display: flex;
		gap: 4px;
		flex-wrap: wrap;
		border-bottom: 1px solid var(--border);
		padding-bottom: 6px;
	}
	.tabs button {
		border: none;
		background: none;
		padding: 5px 10px;
		color: var(--text-2);
	}
	.tabs button.on {
		color: var(--text);
		background: var(--bg-3);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 55vh;
		overflow-y: auto;
	}
	li {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 4px;
		border-bottom: 1px solid var(--border);
	}
	li button {
		padding: 4px 10px;
		font-size: 12.5px;
		white-space: nowrap;
	}
	li select {
		width: auto;
		font-size: 12.5px;
		padding: 4px 6px;
	}
	.text {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.name,
	.sub {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.sub {
		font-size: 12px;
		color: var(--text-2);
	}
	.mono {
		font-family: ui-monospace, monospace;
	}
	.marker {
		width: 14px;
		display: inline-flex;
		justify-content: center;
	}
	.danger {
		color: var(--danger);
	}
	.add {
		align-self: flex-start;
	}
	.small {
		font-size: 12px;
		margin: 0;
	}
	p {
		margin: 0;
	}
	.form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	input,
	select,
	textarea {
		width: 100%;
		font-size: 13px;
	}
	textarea {
		font-family: ui-monospace, monospace;
		font-size: 12px;
	}
	.row {
		display: flex;
		gap: 8px;
	}
	@media (max-width: 560px) {
		li {
			flex-wrap: wrap;
		}
		.text {
			flex-basis: 100%;
		}
	}
</style>
