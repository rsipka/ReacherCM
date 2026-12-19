<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';
	import { t } from '#lib/state/i18n.svelte.js';
	import { autoDetect, setAutoDetect } from '#lib/state/immurok.js';
	import Toggle from '#lib/components/shared/Toggle.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import ImmurokKeys from '#lib/components/vault/ImmurokKeys.svelte';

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
		<span class="setting-description">{t('settings.immurok_manage_desc')}</span>
	</div>
	<Button size="sm" disabled={checking} onclick={() => { result = null; managing = true; }}>{t('settings.immurok_manage')}</Button>
</div>

{#if managing}
	<ImmurokKeys onclose={() => (managing = false)} />
{/if}
