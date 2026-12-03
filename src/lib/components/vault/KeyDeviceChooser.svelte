<!--
	Which devices get an SSH key: all of this person's devices (synced), only
	this one, or a chosen few. For a chosen few the key is sealed so only those
	devices can open it (src-tauri/src/ssh/sealed.rs); the list is every device
	that has opened Reacher CM since this existed.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { sshKeyDevices, type KeyDevice, type KeyScope } from '#lib/ipc/sshkeys.js';

	interface Props {
		scope: KeyScope;
		/** Device ids, for `selected`. */
		selected: string[];
		disabled?: boolean;
	}
	let { scope = $bindable('all'), selected = $bindable([]), disabled = false }: Props = $props();

	let devices = $state<KeyDevice[]>([]);
	let loaded = $state(false);

	onMount(async () => {
		try {
			devices = await sshKeyDevices();
		} catch {
			devices = [];
		}
		// A new choice starts with this device ticked: a key made here is
		// usually meant to be used here.
		if (selected.length === 0) {
			const me = devices.find((d) => d.current);
			if (me) selected = [me.deviceId];
		}
		loaded = true;
	});

	function toggle(id: string, on: boolean): void {
		selected = on ? [...new Set([...selected, id])] : selected.filter((x) => x !== id);
	}
</script>

<fieldset class="choice" {disabled}>
	<legend class="field-label">{t('sshkeys.devices')}</legend>
	<label class="radio"><input type="radio" bind:group={scope} value="all" /> <span>{t('sshkeys.scope_all')}</span></label>
	<label class="radio"><input type="radio" bind:group={scope} value="selected" /> <span>{t('sshkeys.scope_selected')}</span></label>
	{#if scope === 'selected'}
		<div class="devices">
			{#if !loaded}
				<span class="note">…</span>
			{:else}
				{#each devices as d (d.deviceId)}
					<label class="check">
						<input type="checkbox" checked={selected.includes(d.deviceId)} onchange={(e) => toggle(d.deviceId, e.currentTarget.checked)} />
						<span>{d.label}{d.current ? ` (${t('sshkeys.this_device')})` : ''}</span>
					</label>
				{/each}
				<p class="note">{t('sshkeys.devices_missing_hint')}</p>
			{/if}
		</div>
	{/if}
	<label class="radio"><input type="radio" bind:group={scope} value="device" /> <span>{t('sshkeys.scope_device')}</span></label>
</fieldset>

<style>
	.choice {
		display: flex;
		flex-direction: column;
		gap: 6px;
		margin: 0;
		padding: 0;
		border: none;
	}

	.field-label {
		font-size: 0.75rem;
		font-weight: 500;
		color: var(--color-text-secondary);
		margin-bottom: 2px;
	}

	.radio,
	.check {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
	}

	.devices {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding-left: 24px;
	}

	.note {
		margin: 0;
		font-size: 0.75rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}
</style>
