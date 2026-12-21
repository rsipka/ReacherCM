<script lang="ts">
	import { isLinuxDesktop } from '#lib/platform.js';
	import { onMount } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import SshKeyDeploy from './SshKeyDeploy.svelte';

	type Identity = { fingerprint: string; label: string; algorithm: string; publicKey: string };
	let { onclose }: { onclose: () => void } = $props();
	let keys = $state<Identity[]>([]);
	let selected = $state<Identity | null>(null);
	let name = $state('');
	let error = $state('');
	let busy = $state(false);
	let generating = $state(false);
	let generated = $state('');
	let valid = $derived(!!name.trim() && !name.trim().startsWith('-') && new TextEncoder().encode(name.trim()).length <= 24
		&& !keys.some((key) => key.label === name.trim()));

	onMount(() => { void refresh(); });

	async function refresh() {
		busy = true;
		error = '';
		try {
			keys = await invoke<Identity[]>('ssh_agent_keys', { immurok: true });
		} catch (e) {
			keys = [];
			error = String(e);
		} finally {
			busy = false;
		}
	}

	async function generate() {
		if (!valid || busy) return;
		busy = generating = true;
		error = generated = '';
		try {
			generated = await invoke<string>('immurok_generate_ssh', { name: name.trim() });
			name = '';
			await refresh();
		} catch (e) {
			error = String(e);
		} finally {
			busy = generating = false;
		}
	}

	async function copy(line: string) {
		try {
			await writeText(line);
			addToast(t('sshkeys.public_copied'), 'success');
		} catch {
			addToast(t('toast.copy_failed'), 'error');
		}
	}
</script>

{#if selected}
	<SshKeyDeploy mode="deploy" immurok={selected} onclose={() => (selected = null)} />
{:else}
	<Modal open={true} title="Immurok · SSH" maxWidth="580px" onclose={() => !generating && onclose()}>
		<div class="body">
			{#if isLinuxDesktop()}
				<p>{t('sshkeys.immurok_generate')}</p>
				<div class="row">
					<div class="name"><Input label={t('sshkeys.name')} bind:value={name} disabled={busy} placeholder={t('sshkeys.name_placeholder')} /></div>
					<Button variant="primary" disabled={busy || !valid} onclick={generate}>{t(generating ? 'sshkeys.generating' : 'sshkeys.generate')}</Button>
				</div>
				{#if generating && !generated}
					<strong role="status">{t('sshkeys.immurok_press')}</strong>
				{/if}
			{:else}
				<p>{t('settings.immurok_external')}</p>
			{/if}
			{#if error}<p role="alert">{error}</p>{/if}
			<div class="row">
				<p class="name">{t('session.agent_cached')}</p>
				<Button size="sm" disabled={busy} onclick={refresh}>{t('serial.refresh')}</Button>
			</div>
			{#each keys as key (key.fingerprint)}
				<section>
					<strong><bdi>{key.label}</bdi></strong> {key.algorithm}
					{#if generated === key.fingerprint}<strong role="status">{t('sshkeys.generated_title')}</strong>{/if}
					<code>{key.fingerprint}</code>
					<div class="row">
						<Button size="sm" disabled={busy} onclick={() => copy(key.publicKey)}>{t('sshkeys.copy_public')}</Button>
						<Button size="sm" disabled={busy} onclick={() => (selected = key)}>{t('sshkeys.deploy_menu')}</Button>
					</div>
				</section>
			{:else}
				{#if !error && !generating}<p role="status">{t(busy ? 'common.loading' : 'session.agent_empty')}</p>{/if}
			{/each}
		</div>
		{#snippet actions()}
			<Button disabled={generating} onclick={onclose}>{t('common.close')}</Button>
		{/snippet}
	</Modal>
{/if}

<style>
	.body { display: grid; gap: 14px; font-size: 13px; overflow-wrap: anywhere; }
	.row { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; }
	.name { flex: 1 1 190px; }
	p, code { margin: 0; color: var(--color-text-secondary); }
	section { border-top: 1px solid var(--color-border); padding-top: 12px; }
	code { display: block; margin: 4px 0 10px; font-size: 12px; }
	[role="status"] { color: var(--color-accent); }
	[role="alert"] { color: var(--color-danger); }
</style>
