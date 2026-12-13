<script lang="ts">
	import { onDestroy } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { listen } from '@tauri-apps/api/event';
	import Button from '#lib/components/shared/Button.svelte';
	import { qrSvg } from '#lib/ipc/vault.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { scanLinkCode } from '#lib/state/link-scan.js';
	import { refreshAfterIdentitySwitch } from '#lib/state/vault.svelte.js';
	import { isMobile } from '#lib/platform.js';
	import { getSyncAccount } from '#lib/state/preference-sync.svelte.js';
	import { approvalQr, parseApprovalQr, sameSyncAccount } from '#lib/sync/vault-approval-qr.js';
	import { vaultReview } from '#lib/state/vault-approvals.svelte.js';

	interface Request { id: string; label: string; platform: string }
	interface Progress { code: string | null; ready: boolean }

	let { autoStart = false, approvals = false, join = true, onLinked, busy = $bindable(false) }: {
		autoStart?: boolean;
		approvals?: boolean;
		/** Offer "Request access" for this device (off where another card does). */
		join?: boolean;
		onLinked?: () => void;
		busy?: boolean;
	} = $props();

	const mobile = isMobile();
	let pending = $state<Request[]>([]);
	let request = $state<Request | null>(null);
	let recipient = $state<string | null>(null);
	let code = $state<string | null>(null);
	let qr = $state('');
	let working = $state(false);
	let received = $state(false);
	let finished = $state(false);
	let error = $state('');
	let errorParams = $state<Record<string, string>>({});
	let message = $state('');
	/** Checking for other devices' requests failed: said, not hidden. */
	let discoverFailed = $state(false);
	/** When the open request is renewed, for the countdown under the QR. */
	let renewAt = $state(0);
	let now = $state(Date.now());
	let remaining = $derived(Math.max(0, Math.ceil((renewAt - now) / 1000)));
	let timer: ReturnType<typeof setTimeout> | undefined;
	let interval: ReturnType<typeof setInterval> | undefined;
	let destroyed = false;
	let starting = false;

	$effect(() => { busy = working; });
	$effect(() => {
		if (!recipient || code) return;
		const tick = setInterval(() => (now = Date.now()), 1000);
		return () => clearInterval(tick);
	});
	// A notice about a request was opened on this device: go straight to its code.
	$effect(() => {
		const id = vaultReview.id;
		if (!approvals || !id || request || recipient || working) return;
		vaultReview.id = null;
		void claim(pending.find((item) => item.id === id) ?? { id, label: vaultReview.label, platform: '' });
	});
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
			// The server pushes a hint when another device asks for access.
			const unlisten = listen('sync-vault-requests', () => void discover(true)).catch(() => undefined);
			return () => {
				clearInterval(interval);
				void unlisten.then((stop) => stop?.());
			};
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

	async function discover(pushed = false) {
		if ((document.hidden && !pushed) || request) return;
		try {
			const list = await invoke<Request[]>('sync_vault_enrollment_pending');
			if (!destroyed) {
				pending = list;
				discoverFailed = false;
			}
		} catch (cause) {
			// An offline or busy device retries on the next round.
			const reason = describe(cause);
			if (!destroyed && reason !== 'sync_account.busy') discoverFailed = true;
		}
	}

	async function start() {
		if (working || recipient || request) return;
		working = true;
		error = '';
		errorParams = {};
		message = '';
		try {
			const id = await invoke<string>('sync_vault_enrollment_start');
			if (destroyed) {
				void revoke(id, false);
				return;
			}
			recipient = id;
			renewAt = Date.now() + 5 * 60_000;
			now = Date.now();
			void poll(id, false);
			// The QR is the quickest way for a phone to find the request.
			void showQr();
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
		errorParams = {};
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
			errorParams = {};
			const scanned = parseApprovalQr(link);
			if (!scanned) {
				error = 'sync_account.link_qr_invalid';
				return;
			}
			// A QR from a device signed in elsewhere can never be approved
			// here: say where each one is signed in.
			const own = getSyncAccount();
			if (own && scanned.account && !sameSyncAccount(own, scanned.account)) {
				error = 'sync_account.link_qr_other_account';
				errorParams = {
					theirs: `${scanned.account.username} @ ${scanned.account.server}`,
					ours: `${own.username} @ ${own.server}`
				};
				return;
			}
			// Claim it even when this device's list has not shown it yet:
			// the server then says why it cannot be approved, if it cannot.
			const item = pending.find((entry) => entry.id === scanned.id)
				?? { id: scanned.id, label: '', platform: '' };
			await claim(item);
		} catch (cause) {
			error = describe(cause);
		}
	}

	async function showQr() {
		if (!recipient) return;
		try {
			qr = await qrSvg(approvalQr(recipient, getSyncAccount()));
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
			// A request nobody has picked up yet only lives five minutes on
			// the server. Open a new one, with a new QR, rather than leave a
			// QR on screen that every scan reports as expired.
			if (!approve && reason === 'sync_account.link_expired' && !code) {
				clear();
				await start();
				return;
			}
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
	{#if recipient}
		<!-- This device waits for another one to approve it. -->
		{#if received}
			<p class="desc" role="status">{t(working ? 'sync_account.link_downloading' : 'sync_account.link_personal_retry')}</p>
		{:else}
			<div class="waiting" class:matched={!!code}>
				{#if qr && !code}
					<div class="qr" aria-label={t('vault_join.qr_label')}>{@html qr}</div>
				{/if}
				<div class="steps">
					{#if code}
						<span class="label">{t('vault_join.code_title')}</span>
						<strong class="verification" role="status">{code}</strong>
						<span class="desc">{t('vault_join.code_desc')}</span>
					{:else}
						<span class="label">{t('vault_join.waiting_title')}</span>
						<ol class="desc">
							<li>{t('vault_join.step_open')}</li>
							<li>{t('vault_join.step_scan', { where: `${t('settings.title')} > ${t('settings.page_sync')} > ${t('sync_account.link_scan_approval')}` })}</li>
							<li>{t('vault_join.step_compare')}</li>
						</ol>
						{#if remaining > 0}
							<span class="desc renew">{t('vault_join.renews', { time: `${Math.floor(remaining / 60)}:${String(remaining % 60).padStart(2, '0')}` })}</span>
						{/if}
					{/if}
				</div>
			</div>
		{/if}
		<div class="actions">
			<Button variant="ghost" size="sm" disabled={working} onclick={cancel}>{t('common.cancel')}</Button>
			{#if received && !working}
				<Button size="sm" onclick={() => recipient && finish(recipient)}>{t('sync_account.link_retry')}</Button>
			{/if}
		</div>
	{:else if request}
		<!-- This device approves another one. -->
		{@const device = request.label || t('vault_join.unknown_device')}
		<div class="review">
			<span class="label">{t('vault_join.review_title', { device })}</span>
			{#if code}
				<strong class="verification" role="status">{code}</strong>
				<span class="desc">{t('vault_join.review_match', { device })}</span>
			{:else}
				<span class="desc" role="status">{t('sync_account.link_waiting_phone')}</span>
			{/if}
		</div>
		<div class="actions">
			<Button variant="ghost" size="sm" disabled={working} onclick={cancel}>{t('vault_join.deny')}</Button>
			{#if code}
				<Button size="sm" disabled={working} onclick={approve}>{t('sync_account.link_confirm_match')}</Button>
			{/if}
		</div>
	{:else}
		{#if join && !finished}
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
					<Button size="sm" disabled={working} onclick={() => claim(item)}>{t('vault_join.review')}</Button>
				</div>
			{:else}
				{#if !join}<p class="setting-description">{t('vault_join.none_pending')}</p>{/if}
			{/each}
			{#if discoverFailed}
				<p class="setting-description" role="status">{t('sync_account.link_check_failed')}</p>
			{/if}
			{#if mobile}
				<Button variant="ghost" size="sm" disabled={working} onclick={scan}>{t('sync_account.link_scan_approval')}</Button>
			{/if}
		{/if}
	{/if}
	{#if error}<p class="setting-description error" role="alert">{t(error, errorParams)}</p>{/if}
	{#if message}<p class="setting-description" role="status">{t(message)}</p>{/if}
</div>

<style>
	.link-section { padding: 8px 0; min-width: 0; }
	.link-section p { margin: 6px 0; }
	.actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 8px; }
	.verification { display: block; margin: 4px 0; font-size: 1.5rem; font-variant-numeric: tabular-nums; letter-spacing: 0.2em; }
	.error { color: var(--color-danger); }
	.waiting { display: flex; flex-wrap: wrap; gap: 16px; align-items: flex-start; margin-top: 4px; }
	.qr { flex: 0 0 auto; width: min(176px, 100%); box-sizing: border-box; padding: 8px; border-radius: 8px; background: #fff; }
	.qr :global(svg) { display: block; width: 100%; height: auto; }
	.steps, .review { display: grid; gap: 6px; flex: 1 1 200px; min-width: 0; }
	.steps ol { margin: 0; padding-left: 1.2em; display: grid; gap: 4px; }
	.label { font-size: 0.8125rem; font-weight: 600; color: var(--color-text-primary); }
	.desc { font-size: 0.75rem; line-height: 1.4; color: var(--color-text-secondary); overflow-wrap: anywhere; }
	.renew { font-variant-numeric: tabular-nums; }
</style>
