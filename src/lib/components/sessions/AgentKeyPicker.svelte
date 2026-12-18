<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';
	import { t } from '#lib/state/i18n.svelte.js';
	import type { SshOptions } from '#lib/ipc/sessions.js';

	let { pin = $bindable(), disabled }: { pin?: SshOptions['agent_key']; disabled: boolean } = $props();
	let keys = $state<[string, string][]>([]);
	let provider = $state(false);
	let busy = $state(false);
	let error = $state('');

	async function discover(immurok: boolean) {
		provider = immurok;
		busy = true;
		keys = [];
		error = '';
		try {
			keys = await invoke<[string, string][]>('ssh_agent_keys', { immurok });
			if (!keys.length) error = t('session.agent_empty');
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}
</script>

<fieldset disabled={disabled || busy}>
	<legend>{t('session.agent_pin')}</legend>
	<label><input type="radio" checked={!pin} onchange={() => (pin = null)} />{t('session.agent_auto')}</label>
	{#if pin && (provider !== pin.immurok || !keys.some(([fp]) => fp === pin?.fingerprint))}
		<label><input type="radio" checked disabled />{pin.immurok ? 'Immurok' : 'SSH Agent'} · {pin.fingerprint}</label>
	{/if}
	<div>
		<button type="button" onclick={() => discover(false)}>{t('serial.refresh')} · SSH Agent</button>
		{#if typeof navigator !== 'undefined' && navigator.platform.startsWith('Linux')}
			<button type="button" onclick={() => discover(true)}>{t('serial.refresh')} · Immurok</button>
		{/if}
	</div>
	{#each keys as [fingerprint, algorithm]}
		<label>
			<input type="radio" checked={pin?.fingerprint === fingerprint && pin.immurok === provider}
				onchange={() => (pin = { fingerprint, immurok: provider })} />
			{provider ? 'Immurok' : 'SSH Agent'} · {algorithm} · {fingerprint}
		</label>
	{/each}
	{#if busy || error}<span role="status">{busy ? '…' : error}</span>{/if}
</fieldset>

<style>
	fieldset { min-width: 0; border: 0; padding: 0; font-size: 13px; overflow-wrap: anywhere; }
	label, div { display: flex; align-items: center; gap: 6px; margin: 6px 0; }
	button { color: inherit; background: transparent; border: 1px solid currentColor; border-radius: 5px; padding: 5px 9px; cursor: pointer; }
</style>
