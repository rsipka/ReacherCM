<script lang="ts">
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import type { SshOptions } from '#lib/ipc/sessions.js';

	type Key = { fingerprint: string; algorithm: string; label: string; publicKey: string };
	type Provider = {
		name: string;
		immurok: boolean;
		status: 'idle' | 'loading' | 'ready' | 'unavailable';
		keys: Key[];
	};
	const preference = 'ssh.immurok.autoDetect';
	const linux = typeof navigator !== 'undefined' && navigator.platform.startsWith('Linux');
	let { pin = $bindable(), disabled }: { pin?: SshOptions['agent_key']; disabled: boolean } = $props();
	let automatic = $state(true);
	let system = $state<Provider>({ name: 'SSH Agent', immurok: false, status: 'idle', keys: [] });
	let hardware = $state<Provider>({ name: 'Immurok', immurok: true, status: 'idle', keys: [] });
	const group = $props.id();

	onMount(() => {
		try {
			automatic = localStorage.getItem(preference) !== 'off';
		} catch { /* Storage may be disabled. */ }
		if (linux && automatic) void discover(hardware);
		if (pin && !pin.immurok) void discover(system);
	});

	function toggle(enabled: boolean) {
		automatic = enabled;
		try {
			localStorage.setItem(preference, enabled ? 'on' : 'off');
		} catch { /* Keep this editor usable without local storage. */ }
		if (enabled) void discover(hardware);
	}

	async function discover(provider: Provider) {
		if (provider.status === 'loading') return;
		provider.status = 'loading';
		provider.keys = [];
		try {
			provider.keys = await invoke<Key[]>('ssh_agent_keys', { immurok: provider.immurok });
			provider.status = 'ready';
		} catch {
			provider.status = 'unavailable';
		}
	}

	async function copy(key: Key) {
		try {
			await writeText(key.publicKey);
			addToast(t('sshkeys.public_copied'), 'success');
		} catch {
			addToast(t('toast.copy_failed'), 'error');
		}
	}
</script>

<fieldset {disabled}>
	<legend>{t('session.agent_pin')}</legend>
	<label><input type="radio" name={group} checked={!pin} onchange={() => (pin = null)} />{t('session.agent_auto')}</label>
	{#if linux}
		<label><input type="checkbox" checked={automatic} onchange={(e) => toggle(e.currentTarget.checked)} />{t('session.agent_detect')}</label>
	{/if}
	{#each [system, hardware] as provider (provider.name)}
		{#if !provider.immurok || linux || pin?.immurok}
			{@const supported = !provider.immurok || linux}
			<section>
				<header>
					<strong>{provider.name}</strong>
					<span role="status">
						{#if !supported || provider.status === 'unavailable'}
							{t('pwmanager.ref_unavailable_short')}
						{:else if provider.status === 'loading'}
							{t('common.loading')}
						{:else if provider.status === 'ready'}
							{provider.keys.length || t('session.agent_empty')}
						{/if}
					</span>
					{#if supported}
						<button type="button" disabled={provider.status === 'loading'} onclick={() => discover(provider)}>{t('serial.refresh')}</button>
					{/if}
				</header>
				{#if pin && pin.immurok === provider.immurok && !provider.keys.some((key) => key.fingerprint === pin?.fingerprint)}
					<label><input type="radio" name={group} checked disabled /><code>{pin.fingerprint}</code></label>
					{#if provider.status === 'ready'}<small role="alert">{t('session.agent_missing')}</small>{/if}
				{/if}
				{#each provider.keys as key (key.fingerprint)}
					<div class="key">
						<label>
							<input type="radio" name={group} checked={pin?.fingerprint === key.fingerprint && pin.immurok === provider.immurok}
								onchange={() => (pin = { fingerprint: key.fingerprint, immurok: provider.immurok })} />
							<span><bdi>{key.label}</bdi> {key.algorithm}<code>{key.fingerprint}</code></span>
						</label>
						<button type="button" onclick={() => copy(key)}>{t('sshkeys.copy_public')}</button>
					</div>
				{/each}
				{#if provider.immurok && provider.keys.length}
					<small>{t('session.agent_cached')}</small>
				{/if}
			</section>
		{/if}
	{/each}
</fieldset>

<style>
	fieldset { min-width: 0; border: 0; padding: 0; font-size: 13px; overflow-wrap: anywhere; }
	label, header, .key { display: flex; align-items: center; gap: 8px; }
	label { margin: 6px 0; min-width: 0; }
	section { border: 1px solid var(--color-border); border-radius: var(--radius-btn); margin-top: 8px; padding: 10px; }
	header span, small, code { color: var(--color-text-secondary); font-size: 12px; }
	code, small { display: block; }
	.key { flex-wrap: wrap; margin-top: 6px; border-top: 1px solid var(--color-border); padding-top: 6px; }
	button { margin-left: auto; color: var(--color-accent); background: transparent; border: 0; padding: 4px; cursor: pointer; }
	button:hover { background: var(--color-surface-hover); }
</style>
