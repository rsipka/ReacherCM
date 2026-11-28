<script lang="ts">
	import { onDestroy } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import Button from '#lib/components/shared/Button.svelte';
	import { qrSvg } from '#lib/ipc/vault.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { scanLinkCode } from '#lib/state/link-scan.js';
	import { refreshAfterIdentitySwitch } from '#lib/state/vault.svelte.js';
	import { isMobile } from '#lib/platform.js';

	interface Request { id: string; label: string; platform: string }
	interface Progress { code: string | null; ready: boolean }

	let { autoStart = false, approvals = false, onLinked, busy = $bindable(false) }: {
		autoStart?: boolean;
		approvals?: boolean;
		onLinked?: () => void;
		busy?: boolean;
	} = $props();

	const mobile = isMobile();
	const qrPrefix = 'reachercm-vault-approve1:';
	let pending = $state<Request[]>([]);
	let request = $state<Request | null>(null);
	let recipient = $state<string | null>(null);
	let code = $state<string | null>(null);
	let qr = $state('');
	let working = $state(false);
	let received = $state(false);
	let finished = $state(false);
	let error = $state('');
	let message = $state('');
	let timer: ReturnType<typeof setTimeout> | undefined;
	let interval: ReturnType<typeof setInterval> | undefined;
	let destroyed = false;
	let starting = false;

	$effect(() => { busy = working; });
	$effect(() => {
		if (autoStart && !starting) {
			starting = true;
			void start();
		}
	});
	$effect(() => {
		if (approvals) {
			void discover();
			interval = setInterval(discover, 3000);
			return () => clearInterval(interval);
		}
	});

	onDestroy(() => {
		destroyed = true;
		busy = false;
		clearTimeout(timer);
		const id = request?.id ?? recipient;
		if (id && !working) void revoke(id, request !== null);
	});

	function describe(cause: unknown) {
		return cause instanceof Error ? cause.message : String(cause);
	}

	async function discover() {
		if (document.hidden || request) return;
		try {
			const list = await invoke<Request[]>('sync_vault_enrollment_pending');
			if (!destroyed) pending = list;
		} catch {
			// An offline device can retry once it can reach the server.
		}
	}

	async function start() {
		if (working || recipient || request) return;
		working = true;
		error = '';
		message = '';
		try {
			const id = await invoke<string>('sync_vault_enrollment_start');
			if (destroyed) {
				void revoke(id, false);
				return;
			}
			recipient = id;
			void poll(id, false);
		} catch (cause) {
			error = describe(cause);
		} finally {
			working = false;
		}
	}

	async function claim(item: Request) {
		if (working || request || recipient) return;
		working = true;
		error = '';
		message = '';
		try {
			await invoke('sync_vault_enrollment_claim', { id: item.id });
			if (destroyed) {
				void revoke(item.id, true);
				return;
			}
			request = item;
			void poll(item.id, true);
		} catch (cause) {
			error = describe(cause);
		} finally {
			working = false;
		}
	}

	async function scan() {
		try {
			const link = await scanLinkCode();
			if (!link) return;
			const id = link.startsWith(qrPrefix) ? link.slice(qrPrefix.length) : '';
			if (!/^[A-Za-z0-9_-]{43}$/.test(id)) {
				error = 'sync_account.link_qr_invalid';
				return;
			}
			const requests = await invoke<Request[]>('sync_vault_enrollment_pending');
			const item = requests.find((entry) => entry.id === id);
			if (item) await claim(item);
			else error = 'sync_account.link_expired';
		} catch (cause) {
			error = describe(cause);
		}
	}

	async function showQr() {
		if (!recipient) return;
		try {
			qr = await qrSvg(qrPrefix + recipient);
		} catch (cause) {
			error = describe(cause);
		}
	}

	async function poll(id: string, approve: boolean) {
		const current = () => !destroyed && (approve ? request?.id === id : recipient === id);
		if (!current()) return;
		try {
			const result = await invoke<Progress>('sync_vault_enrollment_status', { id, approve });
			if (!current()) return;
			code = result.code;
			if (!approve && result.ready) {
				received = true;
				await finish(id);
				return;
			}
		} catch (cause) {
			if (!current()) return;
			const reason = describe(cause);
			if (reason !== 'sync_account.busy' && reason !== 'sync_account.error_server') {
				error = reason;
				clear();
				if (reason !== 'sync_account.link_expired') void revoke(id, approve);
				return;
			}
		}
		if (current()) timer = setTimeout(() => void poll(id, approve), 1500);
	}

	async function finish(id: string) {
		working = true;
		error = '';
		message = '';
		try {
			const result = await invoke<{ organizationFailures: number; personalPending: boolean }>(
				'sync_vault_enrollment_finish', { id }
			);
			await refreshAfterIdentitySwitch();
			if (destroyed) return;
			onLinked?.();
			if (result.personalPending) error = 'sync_account.link_personal_retry';
			if (!result.personalPending && !result.organizationFailures) {
				finished = true;
				clear();
			}
			if (result.organizationFailures) message = 'sync_account.link_org_retry';
			else if (!result.personalPending) message = 'sync_account.link_complete';
		} catch (cause) {
			const reason = describe(cause);
			error = reason;
			if (reason === 'sync_account.link_expired') clear();
		} finally {
			working = false;
		}
	}

	async function approve() {
		if (!request || !code) return;
		working = true;
		error = '';
		try {
			await invoke('sync_vault_enrollment_approve', { id: request.id });
			clear();
			message = 'sync_account.link_approved';
			void discover();
		} catch (cause) {
			error = describe(cause);
		} finally {
			working = false;
		}
	}

	function clear() {
		clearTimeout(timer);
		request = null;
		recipient = null;
		code = null;
		qr = '';
		received = false;
	}

	function revoke(id: string, approve: boolean) {
		return invoke('sync_vault_enrollment_cancel', { id, approve }).catch(() => {});
	}

	async function cancel() {
		const id = request?.id ?? recipient;
		const approve = request !== null;
		clear();
		if (id) await revoke(id, approve);
		void discover();
	}
</script>

<div class="link-section">
	{#if recipient || request}
		{#if !received || working}
		<p class="setting-description" role="status">
			{t(received ? 'sync_account.link_downloading' : code
				? 'sync_account.link_compare'
				: request ? 'sync_account.link_waiting_phone' : 'sync_account.link_waiting_approver')}
		</p>
		{/if}
		{#if code && !received}<strong class="verification">{code}</strong>{/if}
		{#if qr}
			<div class="qr">{@html qr}</div>
		{/if}
		<div class="actions">
			{#if recipient && !code && !qr}
				<Button variant="ghost" size="sm" onclick={showQr}>{t('sync_account.link_show_qr')}</Button>
			{/if}
			<Button variant="ghost" size="sm" disabled={working} onclick={cancel}>{t('common.cancel')}</Button>
			{#if request && code}
				<Button size="sm" disabled={working} onclick={approve}>{t('sync_account.link_confirm_match')}</Button>
			{:else if recipient && received && !working}
				<Button size="sm" onclick={() => recipient && finish(recipient)}>{t('sync_account.link_retry')}</Button>
			{/if}
		</div>
	{:else}
		{#if !finished}
			<div class="setting-row">
				<div class="setting-info">
					<span class="setting-label">{t('sync_account.link_title')}</span>
					<span class="setting-description">{t('sync_account.link_archive_local')}</span>
				</div>
				<Button variant="secondary" size="sm" disabled={working} onclick={start}>{t('sync_account.link_start')}</Button>
			</div>
		{/if}
		{#if approvals}
			{#each pending as item (item.id)}
				<div class="setting-row">
					<div class="setting-info">
						<span class="setting-label">{t('sync_account.link_request', { device: item.label })}</span>
						<span class="setting-description">{item.platform}</span>
					</div>
					<Button size="sm" disabled={working} onclick={() => claim(item)}>{t('sync_account.link_view_code')}</Button>
				</div>
			{/each}
			{#if mobile}
				<Button variant="ghost" size="sm" disabled={working} onclick={scan}>{t('sync_account.link_scan_approval')}</Button>
			{/if}
		{/if}
	{/if}
	{#if error}<p class="setting-description error" role="alert">{t(error)}</p>{/if}
	{#if message}<p class="setting-description" role="status">{t(message)}</p>{/if}
</div>

<style>
	.link-section { padding: 8px 0; min-width: 0; }
	.link-section p { margin: 6px 0; }
	.actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 8px; }
	.verification { display: block; margin: 10px 0; font-size: 1.5rem; font-variant-numeric: tabular-nums; letter-spacing: 0.2em; }
	.error { color: var(--color-danger); }
	.qr { max-width: 256px; margin-block: 8px; }
	.qr :global(svg) { display: block; width: 100%; height: auto; }
</style>
