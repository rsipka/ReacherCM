<script lang="ts">
	import { isLinuxDesktop, isMac } from '#lib/platform.js';
	import { invoke } from '@tauri-apps/api/core';
	import { t } from '#lib/state/i18n.svelte.js';
	import { autoDetect, setAutoDetect } from '#lib/state/immurok.js';
	import Toggle from '#lib/components/shared/Toggle.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import ImmurokKeys from '#lib/components/vault/ImmurokKeys.svelte';

	const connectionLabels = {
		connected: 'termbar.connected',
		bluetooth: 'termbar.connected',
		connecting: 'sharing.connecting',
		disconnected: 'tabs.disconnected',
		unpaired: 'settings.immurok_unpaired',
		unknown: 'k8s.node_unknown'
	} as const;
	type DeviceStatus = {
		connection: keyof typeof connectionLabels;
		battery: number | null;
		firmware: string | null;
	};
	let status = $state<DeviceStatus | 'loading' | 'unavailable' | null>(null);

	async function checkDevice() {
		if (status === 'loading') return;
		status = 'loading';
		try {
			status = await invoke<DeviceStatus>('immurok_status');
		} catch {
			status = 'unavailable';
		}
	}

	let managing = $state(false);
	let checking = $state(false);
	let result = $state<number | null>(null);

	// Only check on request. The companion may respond from its key cache.
	async function checkAgent() {
		if (checking) return;
		checking = true;
		try {
			const keys = await invoke<unknown[]>('ssh_agent_keys', { immurok: true });
			result = keys.length;
		} catch {
			result = -1;
		} finally {
			checking = false;
		}
	}
</script>

<div class="setting-row">
	<div class="setting-info">
		<span class="setting-label">{t('settings.immurok_status')}</span>
		<div class="setting-description" role="status" aria-live="polite">
			{#if status === 'loading'}
				{t('common.loading')}
			{:else if status === 'unavailable'}
				{t('settings.immurok_no_reply')}
			{:else if status}
				<dl class="diagnostics">
					<dt>{t('settings.immurok_companion')}</dt><dd>{t('k8s.available')}</dd>
					<dt>{isMac() ? 'Bluetooth' : 'Immurok'}</dt><dd>{t(connectionLabels[status.connection])}</dd>
					{#if !isMac()}
						<dt>{t('settings.immurok_battery')}</dt>
						<dd>{status.battery === null ? '—' : status.battery + '%'}</dd>
					{/if}
					<dt>{t('bmc.firmware')}</dt><dd>{status.firmware ?? '—'}</dd>
				</dl>
				{#if isMac()}{t('settings.immurok_mac_status')}{/if}
			{:else}
				{t(isMac() ? 'settings.immurok_mac_status' : 'settings.immurok_status_desc')}
			{/if}
		</div>
	</div>
	<Button size="sm" disabled={status === 'loading' || managing} onclick={checkDevice}>
		{status ? t('serial.refresh') : t('sync_account.check')}
	</Button>
</div>
<div class="setting-row">
	<div class="setting-info">
		<span class="setting-label">{t('session.agent_detect')}</span>
		<span class="setting-description">{t('settings.immurok_hint')}</span>
	</div>
	<Toggle checked={$autoDetect} label={t('session.agent_detect')} hideLabel onchange={setAutoDetect} />
</div>
<div class="setting-row">
	<div class="setting-info">
		<span class="setting-label">Immurok · SSH Agent</span>
		<span class="setting-description">{t('session.agent_cached')}</span>
		<span role="status">
			{#if checking}
				{t('common.loading')}
			{:else if result === -1}
				{t('settings.immurok_unavailable')}
			{:else if result === 0}
				{t('session.agent_empty')}
			{:else if result !== null}
				{t('sidebar.ssh_keys')} · {result}
			{/if}
		</span>
	</div>
	<Button size="sm" disabled={checking || managing} onclick={checkAgent}>{t('sync_account.check')}</Button>
</div>
<div class="setting-row">
	<div class="setting-info">
		<span class="setting-label">{t('sidebar.ssh_keys')}</span>
		<span class="setting-description">{t(isLinuxDesktop() ? 'settings.immurok_manage_desc' : 'settings.immurok_external')}</span>
	</div>
	<Button size="sm" disabled={checking} onclick={() => { result = null; managing = true; }}>{t('settings.immurok_manage')}</Button>
</div>

{#if managing}
	<ImmurokKeys onclose={() => (managing = false)} />
{/if}

<style>
	.diagnostics {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr);
		gap: 4px 16px;
		margin: 6px 0 0;
	}

	.diagnostics dd {
		margin: 0;
		color: var(--color-text-primary);
		overflow-wrap: anywhere;
		font-variant-numeric: tabular-nums;
	}
</style>
