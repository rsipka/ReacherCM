<script lang="ts">
	import { isAgentKeyRef } from '#lib/sessions/agent-key-ref.js';
	/**
	 * Provider logins and tokens from saved credentials. Each row fills one
	 * environment variable (AWS_SECRET_ACCESS_KEY, PROXMOX_VE_PASSWORD,
	 * TF_VAR_…) for every run of the project: the value is read from the
	 * vault when the run starts and given only to that process, never
	 * written into the project's files. The list lives in the project
	 * record, so it travels with the project to another computer.
	 */
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getActiveProject, saveSecretEnv } from '#lib/state/tofu.svelte.js';
	import type { TofuSecretEnv, TofuSecretPart } from '#lib/ipc/tofu.js';
	import { savedCredentialList, type SavedCredential } from '#lib/ipc/savedCredentials.js';
	import Button from '#lib/components/shared/Button.svelte';

	let project = $derived(getActiveProject());

	let credentials = $state<SavedCredential[]>([]);
	let rows = $state<TofuSecretEnv[]>([]);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let saved = $state(false);
	let loadedFor = '';

	/** Variables the common providers read. Names are the providers' own. */
	const PRESETS: { label: string; vars: [string, TofuSecretPart][] }[] = [
		{ label: 'AWS', vars: [['AWS_ACCESS_KEY_ID', 'username'], ['AWS_SECRET_ACCESS_KEY', 'password']] },
		{ label: 'Azure', vars: [['ARM_CLIENT_ID', 'username'], ['ARM_CLIENT_SECRET', 'password']] },
		{ label: 'Google Cloud', vars: [['GOOGLE_CREDENTIALS', 'password']] },
		{ label: 'Proxmox VE (bpg)', vars: [['PROXMOX_VE_USERNAME', 'username'], ['PROXMOX_VE_PASSWORD', 'password']] },
		{ label: 'Proxmox VE API token (bpg)', vars: [['PROXMOX_VE_API_TOKEN', 'password']] },
		{ label: 'MikroTik RouterOS', vars: [['ROS_USERNAME', 'username'], ['ROS_PASSWORD', 'password']] },
		{ label: 'vSphere', vars: [['VSPHERE_USER', 'username'], ['VSPHERE_PASSWORD', 'password']] },
		{ label: 'Hetzner Cloud', vars: [['HCLOUD_TOKEN', 'password']] },
		{ label: 'DigitalOcean', vars: [['DIGITALOCEAN_TOKEN', 'password']] },
		{ label: 'Linode', vars: [['LINODE_TOKEN', 'password']] },
		{ label: 'Cloudflare', vars: [['CLOUDFLARE_API_TOKEN', 'password']] },
		{ label: 'GitHub', vars: [['GITHUB_TOKEN', 'password']] },
		{ label: 'Vault / OpenBao', vars: [['VAULT_TOKEN', 'password']] }
	];

	$effect(() => {
		const p = project;
		if (!p || p.id === loadedFor) return;
		loadedFor = p.id;
		reset();
	});

	function reset() {
		rows = (getActiveProject()?.secretEnv ?? []).map((r) => ({ ...r }));
		error = null;
		saved = false;
	}

	onMount(async () => {
		try {
			credentials = await savedCredentialList();
		} catch (e) {
			error = String(e);
		}
	});

	let usable = $derived(credentials.filter((c) => c.auth_method.type !== 'Agent' && !isAgentKeyRef(c.auth_method.key_id)));
	/** `TF_VAR_<name>` for each of the project's own variables, to pick from. */
	let suggestions = $derived((project?.variables ?? []).map((v) => `TF_VAR_${v.name}`));

	function credential(id: string): SavedCredential | undefined {
		return credentials.find((c) => c.id === id);
	}

	function method(c: SavedCredential): string {
		const a = c.auth_method;
		if (a.type === 'Key') return t('session.auth_key');
		return a.password_ref ? t('session.auth_manager') : t('session.auth_password');
	}

	function add(name = '', part: TofuSecretPart = 'password') {
		rows = [...rows, { name, credentialId: '', part }];
		saved = false;
	}

	function addPreset(e: Event) {
		const sel = e.currentTarget as HTMLSelectElement;
		const preset = PRESETS[Number(sel.value)];
		sel.value = '';
		if (!preset) return;
		for (const [name, part] of preset.vars) {
			if (!rows.some((r) => r.name === name)) add(name, part);
		}
	}

	function remove(i: number) {
		rows = rows.filter((_, j) => j !== i);
		saved = false;
	}

	const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

	function problem(): string | null {
		const seen = new Set<string>();
		for (const r of rows) {
			const name = r.name.trim();
			if (!NAME.test(name)) return t('tofu.secrets_bad_name', { name });
			if (seen.has(name)) return t('tofu.secrets_twice', { name });
			seen.add(name);
			if (!r.credentialId) return t('tofu.secrets_need_credential', { name });
		}
		return null;
	}

	async function save() {
		error = problem();
		if (error) return;
		busy = true;
		try {
			await saveSecretEnv($state.snapshot(rows).map((r) => ({ ...r, name: r.name.trim() })));
			reset();
			saved = true;
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}
</script>

<div class="secrets-panel">
	<section>
		<h3>{t('tofu.secrets_title')}</h3>
		<p class="note">{t('tofu.secrets_desc')}</p>

		{#if rows.length > 0}
			<div class="row head">
				<span>{t('tofu.secrets_variable')}</span>
				<span>{t('tofu.secrets_credential')}</span>
				<span>{t('tofu.secrets_part')}</span>
				<span></span>
			</div>
		{/if}
		{#each rows as row, i (i)}
			{@const c = credential(row.credentialId)}
			<div class="row">
				<input
					class="field mono"
					list="tofu-secret-names"
					bind:value={row.name}
					oninput={() => (saved = false)}
					disabled={busy}
					placeholder="TF_VAR_token"
					aria-label={t('tofu.secrets_variable')}
					spellcheck="false"
					autocomplete="off"
				/>
				<select class="field" bind:value={row.credentialId} onchange={() => (saved = false)} disabled={busy} aria-label={t('tofu.secrets_credential')}>
					{#if !c}<option value={row.credentialId}>{row.credentialId ? t('ansible.logins_missing') : '--'}</option>{/if}
					{#each usable as cred (cred.id)}
						<option value={cred.id}>{cred.name}{cred.username ? ` · ${cred.username}` : ''} · {method(cred)}</option>
					{/each}
				</select>
				<select class="field" bind:value={row.part} onchange={() => (saved = false)} disabled={busy} aria-label={t('tofu.secrets_part')}>
					<option value="password">{t('tofu.secrets_part_password')}</option>
					<option value="username">{t('tofu.secrets_part_username')}</option>
					<option value="privateKey">{t('tofu.secrets_part_key')}</option>
				</select>
				<Button variant="ghost" size="sm" disabled={busy} onclick={() => remove(i)}>{t('common.delete')}</Button>
			</div>
		{/each}
		<datalist id="tofu-secret-names">{#each suggestions as s (s)}<option value={s}></option>{/each}</datalist>

		{#if usable.length === 0}
			<p class="note">{t('ansible.logins_no_credentials')}</p>
		{/if}
		<div class="adders">
			<Button variant="secondary" size="sm" disabled={busy} onclick={() => add()}>{t('tofu.secrets_add')}</Button>
			<select class="field preset" disabled={busy} onchange={addPreset} aria-label={t('tofu.secrets_add_for')}>
				<option value="">{t('tofu.secrets_add_for')}</option>
				{#each PRESETS as p, i (p.label)}
					<option value={String(i)}>{p.label}</option>
				{/each}
			</select>
		</div>
		<p class="hint">{t('tofu.secrets_hint')}</p>
		<p class="hint">{t('tofu.secrets_sensitive_note')}</p>
	</section>

	<div class="actions">
		{#if error}<span class="error">{error}</span>{:else if saved}<span class="ok">{t('ansible.logins_saved')}</span>{/if}
		<span class="spacer"></span>
		<Button variant="ghost" size="sm" disabled={busy} onclick={reset}>{t('ansible.inv_revert')}</Button>
		<Button variant="primary" size="sm" disabled={busy} onclick={save}>{t('ansible.save')}</Button>
	</div>
</div>

<style>
	.secrets-panel {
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
		grid-template-columns: minmax(0, 1fr) minmax(0, 1.3fr) 130px 80px;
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

	.field.mono {
		font-family: var(--font-mono, monospace);
	}

	.field:focus {
		outline: none;
		border-color: var(--color-accent);
	}

	.adders {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}

	.preset {
		max-width: 260px;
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

	@container tofu (max-width: 640px) {
		.row {
			grid-template-columns: 1fr 1fr;
		}
	}
</style>
