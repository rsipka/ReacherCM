<script lang="ts">
	import type { Snippet } from 'svelte';
	import { faCircleCheck, faCircleXmark } from '@fortawesome/free-solid-svg-icons';
	import VaultEnrollment from '#lib/components/account/VaultEnrollment.svelte';
	import SyncVaultSetup from '#lib/components/account/SyncVaultSetup.svelte';
	import { vaultState } from '#lib/state/vault.svelte.js';
	import { onMount } from 'svelte';
	import OrganizationVaults from './OrganizationVaults.svelte';
	import SettingsCard from './SettingsCard.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import AccountSignIn from '#lib/components/account/AccountSignIn.svelte';
	import Toggle from '#lib/components/shared/Toggle.svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { isMobile } from '#lib/platform.js';
	import { syncAccountErrorKey } from '#lib/sync/account.js';
	import { PREFERENCE_CATALOG, PREFERENCE_KEYS, unavailablePreferenceKeys, type PreferenceKey } from '#lib/sync/preference-catalog.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { setNewsAccount } from '#lib/state/news.svelte.js';
	import { checkSyncServer, syncServer } from '#lib/state/sync-server.svelte.js';
	import { APP_SYNC_FEATURES } from '#lib/sync/server-features.js';

	import {
		bindPreferenceAccount, getSyncAccount, preferenceSync, setPreferenceSync, setPreferenceSyncIncluded,
		setShareLocalPreferenceValues, syncPreferences, type SyncAccount
	} from '#lib/state/preference-sync.svelte.js';

	let { vaults }: { vaults: Snippet } = $props();
	let setupVaults = $state(false);
	let linkedRevision = $state(0);
	const mobile = isMobile();
	const unavailableOnDevice = unavailablePreferenceKeys(mobile);
	const groupLabels = {
		general: 'settings.general',
		appearance: 'settings.appearance',
		terminal: 'settings.page_terminal',
		input: 'sync_account.preference_input',
		sessions: 'settings.page_sessions',
		remote: 'settings.rdp_section',
		security: 'settings.security',
	};
	const groups = Object.entries(groupLabels).map(([group, label]) => ({
		label,
		keys: (Object.keys(PREFERENCE_CATALOG) as PreferenceKey[]).filter((key) => PREFERENCE_CATALOG[key].group === group),
	}));
	let needsServerUpdate = $derived(preferenceSync.supported !== null && PREFERENCE_KEYS.some((key) =>
		!preferenceSync.skipped.includes(key) && !preferenceSync.supported?.includes(key)));
	let serverWarning = $derived(syncServer.checked && (syncServer.compat.unknown || syncServer.compat.missing.length > 0));
	let account = $derived(getSyncAccount());
	let server = $state('');
	let label = $state('');
	let managedRemoval = $state(false);
	let managedRemovalBusy = $state(false);
	let action = $state<'load' | 'check' | 'sign-out' | null>('load');
	let checkResult = $state('');
	let error = $state('');
	let message = $state('');

	onMount(() => { void load(); });

	$effect(() => {
		const device = account?.deviceId;
		if (device) void loadManagedRemoval(device);
	});

	async function loadManagedRemoval(device: string): Promise<void> {
		managedRemovalBusy = true;
		try {
			const allowed = await invoke<boolean>('sync_account_managed_removal');
			if (account?.deviceId === device) managedRemoval = allowed;
		} catch {
			if (account?.deviceId === device) managedRemoval = false;
		} finally {
			if (account?.deviceId === device) managedRemovalBusy = false;
		}
	}

	async function changeManagedRemoval(enabled: boolean): Promise<void> {
		managedRemovalBusy = true;
		error = '';
		try {
			managedRemoval = await invoke<boolean>('sync_account_managed_removal', { enabled });
		} catch (cause) {
			error = syncAccountErrorKey(cause);
		} finally {
			managedRemovalBusy = false;
		}
	}

	$effect(() => {
		if (preferenceSync.error === 'sync_account.error_revoked' && action === null) {
			error = preferenceSync.error;
		}
	});

	async function load(): Promise<void> {
		try {
			const saved = await invoke<SyncAccount | null>('sync_account_status');
			bindPreferenceAccount(saved);
			if (saved) {
				server = saved.server;
			}
		} catch (cause) {
			error = syncAccountErrorKey(cause);
		} finally {
			action = null;
		}
	}

	/** Signed in: clear what the sign-in form said before. */
	function signedIn(requested: boolean): void {
		setupVaults = requested;
		checkResult = '';
		error = '';
		message = '';
	}

	async function check(): Promise<void> {
		action = 'check';
		checkResult = '';
		error = '';
		message = '';
		try {
			const checked = await invoke<SyncAccount>('sync_account_check');
			bindPreferenceAccount(checked);
			checkResult = 'sync_account.connected';
			void checkSyncServer(checked, true);
		} catch (cause) {
			checkResult = syncAccountErrorKey(cause);
			if (checkResult === 'sync_account.error_revoked') {
				bindPreferenceAccount(null);
			}
		} finally {
			action = null;
		}
	}

	async function signOut(): Promise<void> {
		action = 'sign-out';
		checkResult = '';
		error = '';
		message = '';
		// Telling the server can take a while; its messages go right away.
		setNewsAccount(null);
		try {
			const revoked = await invoke<boolean>('sync_account_sign_out');
			bindPreferenceAccount(null);
			setupVaults = false;
			if (!revoked) message = 'sync_account.signed_out_locally';
		} catch (cause) {
			setNewsAccount(getSyncAccount());
			error = syncAccountErrorKey(cause);
		} finally {
			action = null;
		}
	}

	async function manage(): Promise<void> {
		try {
			await invoke('sync_account_manage');
		} catch (cause) {
			error = syncAccountErrorKey(cause);
		}
	}
</script>

{#snippet connectionFeedback()}
	<div role="status">
		{#if checkResult}
			{@const connected = checkResult === 'sync_account.connected'}
			<span class="connection-result" class:connected title={t(checkResult)}>
				<FaIcon icon={connected ? faCircleCheck : faCircleXmark} size={16} />
				<span class="sr-only">{t(checkResult)}</span>
			</span>
		{/if}
	</div>
{/snippet}

{#snippet accountFeedback()}
	{#if message}<p class="feedback" role="status">{t(message)}</p>{/if}
	{#if error}<p class="feedback error" role="alert">{t(error)}</p>{/if}
{/snippet}

{#if account}
	<SettingsCard title={t('sync_account.connection_title')}>
		<div class="setting-row">
			<div class="setting-info">
				<span class="setting-label">{t('sync_account.signed_in_as')}</span>
				<span class="setting-description server-address">{account.username}</span>
			</div>
			<div class="setting-control">
				<Button variant="secondary" size="sm" disabled={action !== null} onclick={manage}>
					{t('sync_account.manage')}
				</Button>
			</div>
		</div>
		<div class="setting-row">
			<div class="setting-info">
				<span class="setting-label">{t('sync_account.server')}</span>
				<span class="setting-description server-address">{account.server}</span>
			</div>
			<div class="setting-control">
				<div class="connection-check">
					<Button variant="secondary" size="sm" disabled={action !== null} onclick={check}>
						{t(action === 'check' ? 'sync_account.loading' : 'sync_account.check')}
					</Button>
					{@render connectionFeedback()}
				</div>
			</div>
		</div>
		{#if syncServer.checked}
			<div class="setting-row">
				<div class="setting-info">
					<span class="setting-label">{t('sync_server.version')}</span>
					<span class="setting-description server-address">
						{syncServer.info ? `${syncServer.info.version} (${syncServer.info.commit.slice(0, 12)})` : t('sync_server.version_unknown')}
					</span>
				</div>
			</div>
		{/if}
		{#if serverWarning}
			<div class="server-warning" role="status">
				<p>{t(syncServer.compat.unknown ? 'sync_server.update_unknown' : 'sync_server.update_missing')}</p>
				{#if syncServer.compat.missing.length}
					<ul>
						{#each syncServer.compat.missing as feature (feature)}
							<li>{t(APP_SYNC_FEATURES[feature])}</li>
						{/each}
					</ul>
				{/if}
			</div>
		{/if}
		<div class="setting-row">
			<div class="setting-info">
				<span class="setting-label">{t('sync_account.managed_removal')}</span>
				<span class="setting-description">{t('sync_account.managed_removal_desc')}</span>
			</div>
			<div class="setting-control">
				<Toggle hideLabel label={t('sync_account.managed_removal')} checked={managedRemoval}
					disabled={managedRemovalBusy || action !== null} onchange={changeManagedRemoval} />
			</div>
		</div>
		{@render accountFeedback()}
		<div class="footer-actions">
			<Button variant="ghost" size="sm" disabled={action !== null} onclick={signOut}>
				{t('sync_account.sign_out')}
			</Button>
		</div>
	</SettingsCard>

	{#key account.deviceId}
		<!-- This device's own vaults first: join or start them right here. -->
		<SettingsCard title={t('vault_setup.title')}>
			<SyncVaultSetup heading={false} autoJoin={setupVaults} onLinked={() => (linkedRevision += 1)} />
		</SettingsCard>
		{#if vaultState.hasIdentity}
			<!-- Requests from other devices; joining is offered above. -->
			<SettingsCard title={t('sync_account.device_approvals')}>
				<VaultEnrollment join={false} approvals onLinked={() => (linkedRevision += 1)} />
			</SettingsCard>
		{/if}
	{/key}
	{@render vaults()}
	{#key account.deviceId + '/' + linkedRevision}
		<OrganizationVaults />
	{/key}
	<SettingsCard title={t('sync_account.preferences_title')}>
		<div class="setting-row">
			<div class="setting-info">
				<span class="setting-label">{t('sync_account.sync_preferences')}</span>
				<span class="setting-description">{t('sync_account.sync_preferences_desc')}</span>
			</div>
			<div class="setting-control">
				<Toggle hideLabel label={t('sync_account.sync_preferences')} checked={preferenceSync.enabled}
					disabled={action !== null || preferenceSync.error === 'sync_account.error_revoked'}
					onchange={setPreferenceSync} />
			</div>
		</div>
		<div class="setting-row">
			<div class="setting-info">
				<span class="setting-label">{t('sync_account.share_local_preferences')}</span>
				<span class="setting-description">{t('sync_account.share_local_preferences_desc')}</span>
			</div>
			<div class="setting-control">
				<Toggle hideLabel label={t('sync_account.share_local_preferences')} checked={preferenceSync.shareLocalValues}
					disabled={action !== null} onchange={setShareLocalPreferenceValues} />
			</div>
		</div>
		{#each groups as group (group.label)}
			<details class="preference-group">
				<summary>
					{t(group.label)}
					<span class="setting-description">
						{t('sync_account.preference_selected', { count: String(group.keys.filter((key) =>
							PREFERENCE_KEYS.includes(key) && !preferenceSync.skipped.includes(key)).length) })}
					</span>
				</summary>
				{#each group.keys as key (key)}
					{@const definition = PREFERENCE_CATALOG[key]}
					{@const label = t(definition.label)}
					<div class="setting-row">
						<div class="setting-info">
							<span class="setting-label">{label}</span>
						</div>
						<div class="setting-control">
							{#if definition.kind === 'local' || unavailableOnDevice.includes(key)}
								<span class="setting-description">{t('sync_account.preference_device_only')}</span>
							{:else}
								<select
									class="preference-mode"
									aria-label={label}
									value={preferenceSync.skipped.includes(key) ? 'local' : 'sync'}
									disabled={action !== null}
									onchange={(event) => setPreferenceSyncIncluded(key, event.currentTarget.value === 'sync')}
								>
									<option value="sync">{t('sync_account.preference_sync')}</option>
									<option value="local">{t('sync_account.preference_keep_local')}</option>
								</select>
							{/if}
						</div>
					</div>
				{/each}
			</details>
		{/each}
		{#if preferenceSync.enabled && needsServerUpdate}
			<p class="feedback" role="status">{t('sync_account.preference_server_update')}</p>
		{/if}
		{#if preferenceSync.enabled && preferenceSync.skipped.length < PREFERENCE_KEYS.length}
			<div class="setting-row">
				<div class="setting-info">
					{#if preferenceSync.syncing}<span class="setting-description" role="status">{t('sync_account.syncing')}</span>{/if}
					{#if preferenceSync.error}<span class="setting-description error" role="alert">{t(preferenceSync.error)}</span>{/if}
				</div>
				<div class="setting-control">
					<Button variant="secondary" size="sm" disabled={preferenceSync.syncing || action !== null}
						onclick={() => void syncPreferences()}>{t('sync_account.sync_now')}</Button>
				</div>
			</div>
		{/if}
	</SettingsCard>

{:else if action === 'load'}
	<SettingsCard><p class="feedback" role="status">{t('sync_account.loading')}</p></SettingsCard>
{:else}
	<SettingsCard title={t(mobile ? 'sync_account.setup_title' : 'sync_account.sign_in')}>
		{#if checkResult === 'sync_account.error_revoked'}{@render connectionFeedback()}{/if}
		<AccountSignIn {mobile} bind:server bind:label initialError={error} initialMessage={message} onSignedIn={signedIn} />
	</SettingsCard>
	{@render vaults()}
{/if}

<style>
	.footer-actions { display: flex; flex-wrap: wrap; gap: 8px; justify-content: flex-end; }
	.footer-actions { padding: 8px 0; }
	.server-address { overflow-wrap: anywhere; }
	.connection-check { display: grid; justify-items: center; }
	.connection-result { display: inline-flex; margin-block: 6px; color: var(--color-danger); }
	.connection-result.connected { color: var(--color-success); }
	.preference-group {
		border-bottom: 1px solid var(--color-border);
		padding-inline: 4px;
	}
	.preference-group summary {
		padding: 11px 0;
		cursor: pointer;
		color: var(--color-text-primary);
		font-size: 0.875rem;
		font-weight: 500;
	}
	.preference-group summary span { float: inline-end; font-weight: 400; }
	.preference-mode {
		padding: 7px 10px;
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font: inherit;
		font-size: 0.8125rem;
	}
	.preference-mode:focus-visible { outline: 1px solid var(--color-accent); }
	.feedback { margin: 0; padding: 9px 0; color: var(--color-text-secondary); font-size: 0.8125rem; }
	.error, .setting-description.error { color: var(--color-danger); }
	.server-warning {
		margin: 4px 0 8px;
		padding: 9px 12px;
		border-left: 3px solid var(--color-warning);
		border-radius: 4px;
		background: color-mix(in srgb, var(--color-warning) 10%, transparent);
		font-size: 0.8125rem;
	}
	.server-warning p { margin: 0; }
	.server-warning ul { margin: 6px 0 0; padding-left: 18px; color: var(--color-text-secondary); }
</style>
