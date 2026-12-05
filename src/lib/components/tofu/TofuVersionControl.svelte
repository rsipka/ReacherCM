<!--
	Which program this project runs, said plainly and changeable in place.

	First the engine: Automatic (the app's OpenTofu, else whatever is on
	the computer), OpenTofu, or Terraform. Terraform is never downloaded by
	the app (its licence does not allow passing it on): the chip shows the
	one installed here, and what `.terraform-version` asks for.

	The chip reads "OpenTofu 1.11.4 · managed" (Reach downloaded and verified
	it) or "· system PATH" (whatever the machine has), with "pinned by
	.opentofu-version" when the project asked for it. The select changes the
	pin: pick a managed version, use the PATH, or install the latest.
-->
<script lang="ts">
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getBinaryStatus,
		isBinaryInstalling,
		getBinaryInstallMessage,
		installBinary,
		pinBinary,
		getActiveProject,
		setEngine
	} from '#lib/state/tofu.svelte.js';
	import type { TofuEngine } from '#lib/ipc/tofu.js';

	let status = $derived(getBinaryStatus());
	let installing = $derived(isBinaryInstalling());
	let installMessage = $derived(getBinaryInstallMessage());

	const PATH = '__path__';
	const LATEST = '__latest__';

	let choice = $state('');
	$effect(() => {
		const s = status;
		if (!s) return;
		if (s.pinned) choice = s.pinned;
		else if (s.resolved?.source === 'managed') choice = s.resolved.version ?? '';
		else choice = PATH;
	});

	async function onChange(e: Event) {
		const v = (e.currentTarget as HTMLSelectElement).value;
		if (v === LATEST) {
			await installBinary(null);
			return;
		}
		if (v === PATH) {
			await pinBinary(null);
			return;
		}
		await pinBinary(v);
	}

	let engine = $derived<TofuEngine>(getActiveProject()?.engine ?? 'auto');
	let engineBusy = $state(false);
	let engineError = $state<string | null>(null);

	async function onEngine(e: Event) {
		const v = (e.currentTarget as HTMLSelectElement).value as TofuEngine;
		engineBusy = true;
		engineError = null;
		try {
			await setEngine(v);
		} catch (err) {
			engineError = String(err);
		} finally {
			engineBusy = false;
		}
	}

	let terraform = $derived(engine === 'terraform');
	/** `.terraform-version` asks for another version than the one here. */
	let terraformPinOff = $derived(
		terraform && !!status?.terraformPin && !!status.terraform?.version && status.terraform.version !== status.terraformPin
	);
	let runsName = $derived(status?.resolved?.engine === 'terraform' ? 'Terraform' : 'OpenTofu');

	let sourceLabel = $derived.by(() => {
		if (!status?.resolved) return t('tofu.version_missing');
		return status.resolved.source === 'managed' ? t('tofu.version_managed') : t('tofu.version_path');
	});
</script>

<div class="version-control">
	<select class="target-select program-select" value={engine} disabled={engineBusy || installing} onchange={onEngine} title={t('tofu.engine_title')} aria-label={t('tofu.engine_title')}>
		<option value="auto">{t('tofu.engine_auto')}</option>
		<option value="opentofu">OpenTofu</option>
		<option value="terraform">Terraform</option>
	</select>
	<span class="chip" class:missing={!status?.resolved || terraformPinOff} title={status?.resolved?.path ?? ''}>
		<span class="name">{terraform ? 'Terraform' : runsName}</span>
		{#if installing}
			<span class="spinner"></span>
			<span class="dim">{installMessage ?? t('tofu.version_installing')}</span>
		{:else if terraform}
			{#if status?.resolved}
				<span class="ver mono">{status.resolved.version ?? '—'}</span>
				<span class="dim">· {t('tofu.version_path')}</span>
				{#if terraformPinOff}
					<span class="dim">· {t('tofu.terraform_pin_off', { version: status.terraformPin ?? '' })}</span>
				{/if}
			{:else}
				<span class="dim">{t('tofu.terraform_missing')}</span>
			{/if}
		{:else}
			<span class="ver mono">{status?.resolved?.version ?? '—'}</span>
			<span class="dim">· {sourceLabel}</span>
			{#if status?.pinned && status.pinSource}
				<span class="dim">· {t('tofu.version_pinned', { file: status.pinSource })}</span>
			{/if}
		{/if}
	</span>
	{#if status && !terraform}
		<select class="target-select" value={choice} disabled={installing} onchange={onChange}>
			{#each status.installed as v (v)}
				<option value={v}>{v}</option>
			{/each}
			{#if status.pinned && !status.installed.includes(status.pinned)}
				<option value={status.pinned}>{status.pinned} · {t('tofu.version_missing')}</option>
			{/if}
			<option value={PATH} disabled={!status.pathAvailable}>{t('tofu.version_use_path')}</option>
			<option value={LATEST}>{t('tofu.version_install_latest')}</option>
		</select>
	{/if}
	{#if engineError}<span class="engine-error">{engineError}</span>{/if}
</div>

<style>
	.version-control {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px 10px;
		min-width: 0;
		max-width: 100%;
	}

	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 4px 10px;
		border: 1px solid var(--color-border);
		border-radius: 10px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		white-space: nowrap;
		min-width: 0;
		max-width: 100%;
		overflow: hidden;
	}

	.chip > .dim {
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.chip.missing {
		border-color: color-mix(in srgb, var(--color-warning, #f59e0b) 45%, var(--color-border));
	}

	.name {
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.mono {
		font-family: var(--font-mono, monospace);
		color: var(--color-text-primary);
	}

	.dim {
		color: var(--color-text-tertiary);
	}

	.spinner {
		width: 10px;
		height: 10px;
		border: 2px solid color-mix(in srgb, var(--color-accent) 30%, transparent);
		border-top-color: var(--color-accent);
		border-radius: 50%;
		animation: spin 0.8s linear infinite;
	}

	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}

	.target-select {
		padding: 5px 10px;
		font-size: 0.8125rem;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		font-family: inherit;
		max-width: 220px;
	}

	.program-select {
		max-width: 140px;
	}

	.engine-error {
		font-size: 0.75rem;
		color: var(--color-danger, #ef4444);
	}

	.target-select:disabled {
		opacity: 0.6;
	}
</style>
