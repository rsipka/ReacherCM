<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';
	import Button from '#lib/components/shared/Button.svelte';
	import VaultEnrollment from '#lib/components/account/VaultEnrollment.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getSyncAccount } from '#lib/state/preference-sync.svelte.js';
	import { openSettings } from '#lib/state/shortcuts.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { initIdentity, refreshVaults, vaultState } from '#lib/state/vault.svelte.js';

	/**
	 * The first thing to do with a Reacher CM Sync account on a device: join
	 * the vaults another device already has, or start the account's personal
	 * vault here. Shown in the setup wizard after sign-in and on the start
	 * screen, so nobody has to find it under Settings > Sync.
	 */
	let { autoJoin = false, signIn = false, heading = true, onLinked, busy = $bindable(false) }: {
		/** Just signed in: request access at once when the account already
		 *  has a personal vault this device does not sync. */
		autoJoin?: boolean;
		/** Signed out: offer to sign in (the start screen). */
		signIn?: boolean;
		/** Its own title (off inside a titled card). */
		heading?: boolean;
		onLinked?: () => void;
		busy?: boolean;
	} = $props();

	let account = $derived(getSyncAccount());
	/** null while unknown (loading, offline or an older server). */
	let remotePersonal = $state<boolean | null>(null);
	let syncing = $state(false);
	let joining = $state(false);
	let joinBusy = $state(false);
	let creating = $state(false);
	let error = $state('');

	$effect(() => { busy = creating || joinBusy; });
	let loaded = $state(false);
	$effect(() => {
		if (autoJoin && loaded && remotePersonal === true && !syncing && !creating) joining = true;
	});
	$effect(() => {
		void account?.deviceId;
		void vaultState.hasIdentity;
		void vaultState.locked;
		void load();
	});

	async function load(): Promise<void> {
		if (!account) return;
		try {
			remotePersonal = await invoke<boolean>('vault_account_has_personal');
		} catch {
			remotePersonal = null;
		}
		try {
			syncing = vaultState.hasIdentity && !vaultState.locked
				&& await invoke<boolean>('vault_account_sync_enabled');
		} catch {
			syncing = false;
		}
		loaded = true;
	}

	async function create(): Promise<void> {
		creating = true;
		error = '';
		try {
			if (!vaultState.hasIdentity) await initIdentity('');
			await invoke('vault_enable_account_sync');
			await refreshVaults();
			window.dispatchEvent(new CustomEvent('reach:sessions-changed'));
			syncing = true;
			addToast(t('vault_setup.ready'), 'success');
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			creating = false;
		}
	}
</script>

{#if account}
	<section class="vault-setup">
		{#if heading}
			<p class="title">{t('vault_setup.title')}</p>
			<p class="desc">{t('vault_setup.signed_in', { username: account.username })}</p>
		{/if}
		{#if syncing}
			<p class="desc ok" role="status">{t('vault_setup.ready')}</p>
		{:else}
			<div class="choice" class:recommended={remotePersonal !== false}>
				<p class="label">{t('vault_setup.join_title')}</p>
				{#if !joining}<p class="desc">{t('vault_setup.join_desc')}</p>{/if}
				{#if joining}
					<VaultEnrollment autoStart bind:busy={joinBusy} onLinked={() => { void load(); onLinked?.(); }} />
				{:else}
					<Button size="sm" variant={remotePersonal === false ? 'secondary' : 'primary'} disabled={creating}
						onclick={() => (joining = true)}>{t('sync_account.link_start')}</Button>
				{/if}
			</div>
			{#if !joining}
				<div class="choice" class:recommended={remotePersonal === false}>
					<p class="label">{t('vault_setup.create_title')}</p>
					<p class="desc">{t(remotePersonal ? 'vault_setup.create_exists' : 'vault_setup.create_desc')}</p>
					{#if !remotePersonal}
						<Button size="sm" variant={remotePersonal === false ? 'primary' : 'secondary'} disabled={creating}
							onclick={create}>{t(creating ? 'vault_setup.creating' : 'vault_setup.create')}</Button>
					{/if}
				</div>
			{/if}
		{/if}
		{#if vaultState.hasIdentity && !joining}
			<div class="choice">
				<p class="label">{t('vault_setup.shared_title')}</p>
				<p class="desc">{t('vault_setup.shared_desc')}</p>
				<Button size="sm" variant="ghost" onclick={() => openSettings('organization.vaults')}>{t('vault_setup.shared')}</Button>
			</div>
		{/if}
		{#if error}<p class="desc error" role="alert">{t(error)}</p>{/if}
	</section>
{:else if signIn}
	<section class="vault-setup">
		<p class="title">{t('vault_setup.sign_in_title')}</p>
		<p class="desc">{t('vault_setup.sign_in_desc')}</p>
		<Button size="sm" onclick={() => openSettings('sync_account.server')}>{t('vault_setup.sign_in')}</Button>
	</section>
{/if}

<style>
	.vault-setup {
		display: grid;
		gap: 8px;
		width: 100%;
		text-align: left;
	}
	.vault-setup p { margin: 0; }
	.title { font-size: 0.875rem; font-weight: 600; color: var(--color-text-primary); }
	.label { font-size: 0.8125rem; font-weight: 600; color: var(--color-text-primary); }
	.desc { font-size: 0.75rem; line-height: 1.4; color: var(--color-text-secondary); overflow-wrap: anywhere; }
	.ok { color: var(--color-success, var(--color-text-primary)); }
	.error { color: var(--color-danger); }
	.choice {
		display: grid;
		gap: 6px;
		justify-items: start;
		padding: 10px 12px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-card, 8px);
		background: var(--color-bg-elevated);
	}
	.choice.recommended { border-color: var(--color-accent); }
</style>
