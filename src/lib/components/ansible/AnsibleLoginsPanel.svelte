<script lang="ts">
	import { isAgentKeyRef } from '#lib/sessions/agent-key-ref.js';
	/**
	 * Which saved credential logs in to which hosts, and where the Ansible
	 * Vault password comes from. Nothing here is written into the project's
	 * files: at run time the credentials are read from the vault and given
	 * to Ansible as a second inventory source next to the run, removed when
	 * the run ends. The settings live in the project record, so they travel
	 * with the project to another computer.
	 */
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getActiveProject, getProjectFiles, saveProjectSettings } from '#lib/state/ansible.svelte.js';
	import { ansibleReadFile, type AnsibleLogin, type AnsibleLoginTarget, type VaultPasswordSetting } from '#lib/ipc/ansible.js';
	import { savedCredentialList, type SavedCredential } from '#lib/ipc/savedCredentials.js';
	import { isInventoryFile } from '#lib/ansible/files.js';
	import { formatOf, parseInventory } from '#lib/ansible/inventory.js';
	import Button from '#lib/components/shared/Button.svelte';
	import Input from '#lib/components/shared/Input.svelte';

	let project = $derived(getActiveProject());

	let credentials = $state<SavedCredential[]>([]);
	let logins = $state<AnsibleLogin[]>([]);
	let vaultMode = $state<VaultPasswordSetting['mode']>('none');
	let vaultCredential = $state('');
	let vaultTyped = $state('');
	let hasTyped = $state(false);
	let hostNames = $state<string[]>([]);
	let groupNames = $state<string[]>([]);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let saved = $state(false);
	let loadedFor = '';

	// The form follows the project, and is reset when another one opens.
	$effect(() => {
		const p = project;
		if (!p || p.id === loadedFor) return;
		loadedFor = p.id;
		reset();
	});

	function reset() {
		const p = getActiveProject();
		if (!p) return;
		logins = (p.logins ?? []).map((l) => ({ ...l }));
		hasTyped = !!p.vaultPassword;
		vaultTyped = '';
		vaultCredential = p.vaultPasswordCredential ?? '';
		vaultMode = p.vaultPasswordCredential ? 'credential' : p.vaultPassword ? 'typed' : 'none';
		error = null;
		saved = false;
	}

	onMount(async () => {
		try {
			credentials = await savedCredentialList();
		} catch (e) {
			error = String(e);
		}
		await loadNames();
	});

	/** Host and group names from the project's inventory files, to pick from. */
	async function loadNames() {
		const p = getActiveProject();
		if (!p) return;
		const hosts = new Set<string>();
		const groups = new Set<string>();
		for (const f of getProjectFiles().filter(isInventoryFile)) {
			try {
				const inv = parseInventory(await ansibleReadFile(p.id, f), formatOf(f));
				inv.hosts.forEach((h) => hosts.add(h.name));
				inv.groups.filter((g) => g.name !== 'all').forEach((g) => groups.add(g.name));
			} catch {
				// A file that does not parse just offers no names.
			}
		}
		hostNames = [...hosts].sort();
		groupNames = [...groups].sort();
	}

	let passwordCredentials = $derived(credentials.filter((c) => c.auth_method.type === 'Password'));
	let loginCredentials = $derived(credentials.filter((c) => c.auth_method.type !== 'Agent' && !isAgentKeyRef(c.auth_method.key_id)));

	function credential(id: string): SavedCredential | undefined {
		return credentials.find((c) => c.id === id);
	}

	function method(c: SavedCredential): string {
		const a = c.auth_method;
		if (a.type === 'Key') return t('session.auth_key');
		return a.password_ref ? t('session.auth_manager') : t('session.auth_password');
	}

	function add() {
		const target: AnsibleLoginTarget = logins.some((l) => l.target === 'all') ? 'group' : 'all';
		logins = [...logins, { target, name: '', credentialId: loginCredentials[0]?.id ?? '', becomePassword: false }];
		saved = false;
	}

	function remove(i: number) {
		logins = logins.filter((_, j) => j !== i);
		saved = false;
	}

	function problem(): string | null {
		for (const l of logins) {
			if (!l.credentialId) return t('ansible.logins_need_credential');
			if (l.target !== 'all' && !l.name.trim()) return t('ansible.logins_need_name');
		}
		if (vaultMode === 'credential' && !vaultCredential) return t('ansible.vault_pw_need_credential');
		if (vaultMode === 'typed' && !hasTyped && !vaultTyped) return t('ansible.vault_pw_need_typed');
		return null;
	}

	async function save() {
		error = problem();
		if (error) return;
		const vault: VaultPasswordSetting =
			vaultMode === 'credential'
				? { mode: 'credential', credentialId: vaultCredential }
				: vaultMode === 'typed'
					? { mode: 'typed', password: vaultTyped || null }
					: { mode: 'none' };
		busy = true;
		try {
			await saveProjectSettings($state.snapshot(logins), vault);
			hasTyped = vaultMode === 'typed';
			vaultTyped = '';
			saved = true;
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}
</script>

<div class="logins-panel">
	<section>
		<h3>{t('ansible.logins_title')}</h3>
		<p class="note">{t('ansible.logins_desc')}</p>

		{#if logins.length > 0}
			<div class="row head">
				<span>{t('ansible.logins_for')}</span>
				<span>{t('ansible.logins_name')}</span>
				<span>{t('ansible.logins_credential')}</span>
				<span>{t('ansible.logins_become')}</span>
				<span></span>
			</div>
		{/if}
		{#each logins as login, i (i)}
			{@const c = credential(login.credentialId)}
			<div class="row">
				<select class="field" bind:value={login.target} onchange={() => (saved = false)} disabled={busy} aria-label={t('ansible.logins_for')}>
					<option value="all">{t('ansible.logins_all')}</option>
					<option value="group">{t('ansible.logins_group')}</option>
					<option value="host">{t('ansible.logins_host')}</option>
				</select>
				{#if login.target === 'all'}
					<span class="muted">{t('ansible.logins_every_host')}</span>
				{:else}
					<input
						class="field"
						list={login.target === 'group' ? 'ansible-login-groups' : 'ansible-login-hosts'}
						bind:value={login.name}
						oninput={() => (saved = false)}
						disabled={busy}
						placeholder={login.target === 'group' ? 'webservers' : 'web01'}
						aria-label={t('ansible.logins_name')}
						spellcheck="false"
					/>
				{/if}
				<select class="field" bind:value={login.credentialId} onchange={() => (saved = false)} disabled={busy} aria-label={t('ansible.logins_credential')}>
					{#if !c}<option value={login.credentialId}>{login.credentialId ? t('ansible.logins_missing') : '--'}</option>{/if}
					{#each loginCredentials as cred (cred.id)}
						<option value={cred.id}>{cred.name}{cred.username ? ` · ${cred.username}` : ''} · {method(cred)}</option>
					{/each}
				</select>
				<label class="check" title={t('ansible.logins_become_title')}>
					<input type="checkbox" bind:checked={login.becomePassword} onchange={() => (saved = false)} disabled={busy || c?.auth_method.type !== 'Password'} />
					sudo
				</label>
				<Button variant="ghost" size="sm" disabled={busy} onclick={() => remove(i)}>{t('common.delete')}</Button>
			</div>
			{#if login.target === 'host' && login.name.trim() && hostNames.length > 0 && !hostNames.includes(login.name.trim())}
				<p class="warn">{t('ansible.logins_unknown_host')}</p>
			{/if}
		{/each}
		<datalist id="ansible-login-groups">{#each groupNames as g (g)}<option value={g}></option>{/each}</datalist>
		<datalist id="ansible-login-hosts">{#each hostNames as h (h)}<option value={h}></option>{/each}</datalist>

		{#if loginCredentials.length === 0}
			<p class="note">{t('ansible.logins_no_credentials')}</p>
		{:else}
			<div><Button variant="secondary" size="sm" disabled={busy} onclick={add}>{t('ansible.logins_add')}</Button></div>
		{/if}
		<p class="hint">{t('ansible.logins_hint')}</p>
	</section>

	<section>
		<h3>{t('ansible.vault_pw_title')}</h3>
		<p class="note">{t('ansible.vault_pw_desc')}</p>
		<div class="choices" role="radiogroup">
			<label class="choice">
				<input type="radio" name="vault-pw" value="none" bind:group={vaultMode} onchange={() => (saved = false)} disabled={busy} />
				{t('ansible.vault_pw_none')}
			</label>
			<label class="choice">
				<input type="radio" name="vault-pw" value="credential" bind:group={vaultMode} onchange={() => (saved = false)} disabled={busy} />
				{t('ansible.vault_pw_credential')}
			</label>
			{#if vaultMode === 'credential'}
				<select class="field indent" bind:value={vaultCredential} onchange={() => (saved = false)} disabled={busy} aria-label={t('ansible.vault_pw_credential')}>
					<option value="">--</option>
					{#each passwordCredentials as cred (cred.id)}
						<option value={cred.id}>{cred.name}</option>
					{/each}
				</select>
			{/if}
			<label class="choice">
				<input type="radio" name="vault-pw" value="typed" bind:group={vaultMode} onchange={() => (saved = false)} disabled={busy} />
				{t('ansible.vault_pw_typed')}
			</label>
			{#if vaultMode === 'typed'}
				<div class="indent">
					<Input
						type="password"
						bind:value={vaultTyped}
						oninput={() => (saved = false)}
						disabled={busy}
						autocomplete="new-password"
						placeholder={hasTyped ? t('ansible.vault_pw_keep') : t('ansible.vault_pw_placeholder')}
					/>
				</div>
			{/if}
		</div>
	</section>

	<div class="actions">
		{#if error}<span class="error" role="alert">{error}</span>{:else if saved}<span class="ok">{t('ansible.logins_saved')}</span>{/if}
		<span class="spacer"></span>
		<Button variant="ghost" size="sm" disabled={busy} onclick={reset}>{t('ansible.inv_revert')}</Button>
		<Button variant="primary" size="sm" disabled={busy} onclick={save}>{t('common.save')}</Button>
	</div>
</div>

<style>
	.logins-panel {
		padding: 16px;
		display: flex;
		flex-direction: column;
		gap: 20px;
		max-width: 900px;
	}

	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	h3 {
		margin: 0;
		font-size: 0.75rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--color-text-secondary);
	}

	.note,
	.hint {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
	}

	.hint {
		font-size: 0.75rem;
	}

	.row {
		display: grid;
		grid-template-columns: 130px minmax(0, 1fr) minmax(0, 1.4fr) 70px 80px;
		align-items: center;
		gap: 8px;
	}

	.row.head span {
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--color-text-secondary);
	}

	.field {
		min-width: 0;
		padding: 6px 8px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
		font-family: inherit;
	}

	.field:focus {
		outline: none;
		border-color: var(--color-accent);
	}

	.warn {
		margin: -4px 0 0 138px;
		font-size: 0.75rem;
		color: var(--color-warning, #f59e0b);
	}

	.muted {
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		font-style: italic;
	}

	.check {
		display: flex;
		align-items: center;
		gap: 4px;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.choices {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.choice {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.indent {
		margin-left: 24px;
		max-width: 360px;
	}

	.actions {
		display: flex;
		align-items: center;
		gap: 8px;
	}

	.spacer {
		flex: 1;
	}

	.error {
		font-size: 0.8125rem;
		color: var(--color-danger, #ef4444);
	}

	.ok {
		font-size: 0.8125rem;
		color: var(--color-success, #22c55e);
	}
</style>
