<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { SvelteMap, SvelteSet } from 'svelte/reactivity';
	import { faPen } from '@fortawesome/free-solid-svg-icons';
	import { tunnelCreate, tunnelUpdate, tunnelStart, tunnelStop, tunnelRemove, tunnelList, type TunnelConfig } from '#lib/ipc/tunnel.js';
	import { sessionList, sessionKind, sessionApproveSecretRefs, untrustedRefsFromError, type UntrustedRefs, type SessionConfig } from '#lib/ipc/sessions.js';
	import SessionOptions from '#lib/components/sessions/SessionOptions.svelte';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import UntrustedRefsDialog from '#lib/components/pwmanager/UntrustedRefsDialog.svelte';
	import TunnelCard from './TunnelCard.svelte';
	import WireGuardPanel from './WireGuardPanel.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';

	const TUNNEL_TYPES = [
		{ type: 'Local', label: 'tunnel.local_forward' },
		{ type: 'Dynamic', label: 'tunnel.dynamic' }
	] as const;

	let tunnels = $state<TunnelConfig[]>([]);
	let sessions = $state<SessionConfig[]>([]);
	let sessionsError = $state('');
	let loading = $state(true);
	let formMode = $state<{ tunnelId?: string } | null>(null);
	let formElement = $state<HTMLDivElement>();
	let formSessionId = $state('');
	let formType = $state<TunnelConfig['tunnel_type']>('Local');
	let formLocalPort = $state('8080');
	let formRemoteHost = $state('localhost');
	let formRemotePort = $state('80');
	let saving = $state(false);
	const busy = new SvelteSet<string>();
	const starts = new SvelteMap<string, AbortController>();
	let editingId = $derived(formMode?.tunnelId);
	let editingTunnel = $derived(tunnels.find((tunnel) => tunnel.id === editingId));
	let canSave = $derived(
		!saving &&
		sessions.some((session) => session.id === formSessionId) &&
		(!editingId || (editingTunnel?.status === 'stopped' && !busy.has(editingId)))
	);

	let approval = $state<{ tunnel: TunnelConfig; asked: UntrustedRefs } | null>(null);
	let approving = $state(false);
	let approvalError = $state<string | undefined>();
	let listRequest = 0;

	async function loadTunnels(): Promise<void> {
		const request = ++listRequest;
		try {
			const list = await tunnelList();
			if (request === listRequest) tunnels = list;
		} catch (err) {
			console.error('Failed to load tunnels:', err);
		} finally {
			if (request === listRequest) loading = false;
		}
	}

	function sessionLabel(session: SessionConfig): string {
		return `${session.name} (${session.username}@${session.host}:${session.port})`;
	}

	function labelOf(id: string): string {
		const session = sessions.find((s) => s.id === id);
		return session ? sessionLabel(session) : t('tunnel.ssh_session_unavailable');
	}

	async function loadSessions(): Promise<void> {
		sessionsError = '';
		try {
			sessions = (await sessionList()).filter((session) => sessionKind(session) === 'ssh');
		} catch (err) {
			sessionsError = String(err);
		}
	}

	onMount(() => {
		void loadTunnels();
		void loadSessions();
		const timer = window.setInterval(() => {
			if (busy.size || starts.size || tunnels.some((tunnel) => tunnel.status !== 'stopped')) void loadTunnels();
		}, 2000);
		const reload = () => void loadSessions();
		window.addEventListener('reach:sessions-changed', reload);
		return () => {
			window.clearInterval(timer);
			window.removeEventListener('reach:sessions-changed', reload);
		};
	});

	async function openTunnelForm(tunnel?: TunnelConfig): Promise<void> {
		if (saving) return;
		formSessionId = tunnel?.session_id ?? (sessions.length === 1 ? sessions[0].id : '');
		formType = tunnel?.tunnel_type ?? 'Local';
		formLocalPort = String(tunnel?.local_port ?? 8080);
		formRemoteHost = tunnel?.remote_host || 'localhost';
		formRemotePort = String(tunnel?.remote_port || 80);
		formMode = { tunnelId: tunnel?.id };
		await tick();
		formElement?.focus();
	}

	async function handleSaveTunnel(): Promise<void> {
		if (!formMode || !canSave) return;
		const tunnelId = formMode.tunnelId;
		const localPort = Number(formLocalPort);
		const remotePort = Number(formRemotePort);
		const dynamic = formType === 'Dynamic';

		if (!Number.isInteger(localPort) || localPort < 1 || localPort > 65535) {
			addToast(t('tunnel.invalid_local_port'), 'error');
			return;
		}
		if (!dynamic && (!Number.isInteger(remotePort) || remotePort < 1 || remotePort > 65535)) {
			addToast(t('tunnel.invalid_remote_port'), 'error');
			return;
		}
		if (!dynamic && !formRemoteHost.trim()) {
			addToast(t('tunnel.remote_host_required'), 'error');
			return;
		}

		try {
			saving = true;
			const remoteHost = dynamic ? '' : formRemoteHost.trim();
			const destinationPort = dynamic ? 0 : remotePort;
			if (tunnelId) {
				await tunnelUpdate(tunnelId, formType, localPort, remoteHost, destinationPort, formSessionId);
			} else {
				await tunnelCreate(formType, localPort, remoteHost, destinationPort, formSessionId);
			}
			await loadTunnels();
			formMode = null;
			addToast(t(tunnelId ? 'tunnel.updated_toast' : 'tunnel.created_toast', { port: localPort }), 'success');
		} catch (err) {
			addToast(t(tunnelId ? 'toast.tunnel_update_failed' : 'toast.tunnel_create_failed', { error: String(err) }), 'error');
			await loadTunnels();
		} finally {
			saving = false;
		}
	}

	async function handleStart(tunnel: TunnelConfig): Promise<void> {
		if (busy.has(tunnel.id) || starts.has(tunnel.id) || approval) return;
		const attempt = new AbortController();
		starts.set(tunnel.id, attempt);
		try {
			await tunnelStart(tunnel.id, attempt.signal);
			if (attempt.signal.aborted) return;
			addToast(t('tunnel.started_toast', { port: tunnel.local_port }), 'success');
		} catch (err) {
			if (attempt.signal.aborted) return;
			const asked = untrustedRefsFromError(err);
			if (asked && !approval) {
				approvalError = undefined;
				approval = { tunnel, asked };
			} else {
				addToast(t('toast.tunnel_start_failed', { error: String(err) }), 'error');
			}
		} finally {
			starts.delete(tunnel.id);
			void loadTunnels();
		}
	}

	async function allowRefs(): Promise<void> {
		if (!approval || approving) return;
		const { tunnel, asked } = approval;
		approving = true;
		approvalError = undefined;
		try {
			await sessionApproveSecretRefs(asked);
			approval = null;
		} catch (err) {
			approvalError = String(err);
			return;
		} finally {
			approving = false;
		}
		await handleStart(tunnel);
	}

	async function handleStop(tunnel: TunnelConfig, remove = false): Promise<void> {
		if (busy.has(tunnel.id)) return;
		if (!remove) starts.get(tunnel.id)?.abort();
		busy.add(tunnel.id);
		try {
			if (remove) {
				await tunnelRemove(tunnel.id);
				addToast(t('tunnel.removed_toast'), 'info');
			} else {
				await tunnelStop(tunnel.id);
				addToast(t('tunnel.stopped_toast', { port: tunnel.local_port }), 'info');
			}
		} catch (err) {
			addToast(t(remove ? 'toast.tunnel_remove_failed' : 'toast.tunnel_stop_failed', { error: String(err) }), 'error');
		} finally {
			await loadTunnels();
			busy.delete(tunnel.id);
		}
	}
</script>

<div class="tunnel-manager">
	<WireGuardPanel />

	<div class="actions-row">
		<button class="new-tunnel-btn" onclick={() => openTunnelForm()} disabled={saving}>
			<svg width="14" height="14" viewBox="0 0 24 24" fill="none">
				<path
					d="M12 5v14M5 12h14"
					stroke="currentColor"
					stroke-width="2"
					stroke-linecap="round"
				/>
			</svg>
			{t('tunnel.new')}
		</button>
	</div>

	{#if formMode}
		<div class="create-form" bind:this={formElement} tabindex="-1">
			<div class="form-header">
				<span class="form-title">{t(editingId ? 'tunnel.edit_tunnel' : 'tunnel.create_tunnel')}</span>
				<button class="form-close" onclick={() => (formMode = null)} disabled={saving} aria-label={t('common.close')}>
					<svg width="12" height="12" viewBox="0 0 14 14" fill="none">
						<path d="M1 1L13 13M13 1L1 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
					</svg>
				</button>
			</div>

			<div class="form-body">
				<label class="session-field">
					<span>{t('tunnel.ssh_session')}</span>
					<select bind:value={formSessionId} disabled={saving || !sessions.length}>
						<option value="" disabled>{t('tunnel.pick_ssh_session')}</option>
						{#if formSessionId && !sessions.some((session) => session.id === formSessionId)}
							<option value={formSessionId} disabled>{t('tunnel.ssh_session_unavailable')}</option>
						{/if}
						<SessionOptions {sessions} label={sessionLabel} />
					</select>
				</label>
				{#if sessionsError}
					<p class="empty-state">{sessionsError}</p>
				{:else if !sessions.length}
					<p class="empty-state">{t('tunnel.no_ssh_sessions')}</p>
				{/if}
				<div class="type-selector">
					{#each TUNNEL_TYPES as tt (tt.type)}
						<button
							class="type-option"
							class:selected={formType === tt.type}
							onclick={() => (formType = tt.type)}
							disabled={saving}
						>
							{t(tt.label)}
						</button>
					{/each}
				</div>

				<Input label={t('tunnel.local_port')} bind:value={formLocalPort} inputmode="numeric" placeholder="8080" disabled={saving} />
				{#if formType !== 'Dynamic'}
					<Input label={t('tunnel.remote_host')} bind:value={formRemoteHost} placeholder="localhost" disabled={saving} />
					<Input label={t('tunnel.remote_port')} bind:value={formRemotePort} inputmode="numeric" placeholder="80" disabled={saving} />
				{/if}
				{#if editingTunnel && editingTunnel.status !== 'stopped'}
					<p class="empty-state" role="status">{t('tunnel.stop_before_saving')}</p>
				{/if}

				<div class="form-actions">
					<Button variant="ghost" size="sm" onclick={() => (formMode = null)} disabled={saving}>{t('common.cancel')}</Button>
					<Button variant="primary" size="sm" onclick={handleSaveTunnel} disabled={!canSave}>
						{editingId ? t('common.save') : saving ? t('tunnel.creating') : t('tunnel.create')}
					</Button>
				</div>
			</div>
		</div>
	{/if}

	{#if loading}
		<div class="loading-state">
			<span class="spinner"></span>
			<span class="loading-text">{t('tunnel.loading')}</span>
		</div>
	{:else if tunnels.length === 0 && !formMode}
		<p class="empty-state">{t('tunnel.no_tunnels')}</p>
	{:else}
		{#if tunnels.length > 0}
			<div class="divider"></div>
			<div class="tunnels-scroll">
				{#each tunnels as tunnel (tunnel.id)}
					<div class="tunnel-row">
						<TunnelCard
							tunnel={starts.has(tunnel.id) ? { ...tunnel, status: 'starting' } : tunnel}
							sessionLabel={labelOf(tunnel.session_id)}
							busy={busy.has(tunnel.id) || (saving && editingId === tunnel.id)}
							onstart={() => handleStart(tunnel)}
							onstop={() => handleStop(tunnel)}
						/>
						<button
							class="row-action"
							onclick={() => openTunnelForm(tunnel)}
							disabled={saving || busy.has(tunnel.id) || starts.has(tunnel.id)}
							title={t('tunnel.edit_tunnel')}
							aria-label={t('tunnel.edit_tunnel')}
						>
							<FaIcon icon={faPen} size={12} />
						</button>
						<button
							class="row-action delete-btn"
							onclick={() => handleStop(tunnel, true)}
							disabled={busy.has(tunnel.id) || starts.has(tunnel.id) || tunnel.status === 'starting' || editingId === tunnel.id}
							title={t('tunnel.remove')}
							aria-label={t('tunnel.remove')}
						>
							<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
								<path d="M3 6h18" />
								<path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6" />
								<path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2" />
							</svg>
						</button>
					</div>
				{/each}
			</div>
		{/if}
	{/if}
</div>

<UntrustedRefsDialog
	asked={approval?.asked ?? null}
	busy={approving}
	error={approvalError}
	onallow={() => void allowRefs()}
	oncancel={() => { if (!approving) approval = null; }}
/>

<style>
	.tunnel-manager {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 4px 0;
	}

	.actions-row {
		display: flex;
		gap: 6px;
	}

	.new-tunnel-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: 1;
		padding: 8px 10px;
		font-family: var(--font-sans);
		font-size: 0.8125rem;
		font-weight: 500;
		border-radius: var(--radius-btn);
		cursor: pointer;
		color: var(--color-accent);
		background: transparent;
		border: 1px solid var(--color-accent);
		transition:
			background-color var(--duration-default) var(--ease-default),
			color var(--duration-default) var(--ease-default);
	}

	.new-tunnel-btn:hover {
		background-color: rgba(0, 122, 255, 0.1);
	}

	.new-tunnel-btn:active {
		transform: scale(0.98);
	}

	.create-form {
		border: 1px solid var(--color-border);
		border-radius: var(--radius-card, 8px);
		overflow: hidden;
	}

	.form-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 8px 10px;
		border-bottom: 1px solid var(--color-border);
		background-color: var(--color-surface-hover);
	}

	.form-title {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.form-close {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 20px;
		height: 20px;
		padding: 0;
		border: none;
		border-radius: 4px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.form-close:hover {
		background-color: var(--color-surface-active);
		color: var(--color-text-primary);
	}

	.form-body {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 10px;
	}

	.session-field {
		display: grid;
		gap: 4px;
		min-width: 0;
		color: var(--color-text-secondary);
		font-size: 0.75rem;
	}

	.session-field select {
		min-width: 0;
		width: 100%;
		padding: 6px 8px;
		font: inherit;
		color: var(--color-text-primary);
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
	}

	/* The app's segmented control: a recessed track, the choice raised out
	   of it. Labels wrap rather than being cut in a narrow sidebar. */
	.type-selector {
		display: flex;
		gap: 2px;
		padding: 2px;
		background: var(--color-bg-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
	}

	.type-option {
		flex: 1;
		min-width: 0;
		padding: 5px 6px;
		line-height: 1.2;
		text-wrap: balance;
		font-family: var(--font-sans);
		font-size: 0.75rem;
		font-weight: 500;
		border: none;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition:
			background-color var(--duration-default) var(--ease-default),
			color var(--duration-default) var(--ease-default);
	}

	.type-option:hover {
		color: var(--color-text-primary);
	}

	.type-option.selected {
		background-color: var(--color-bg-elevated);
		color: var(--color-accent);
		box-shadow: 0 1px 2px rgba(0, 0, 0, 0.25), inset 0 0 0 1px var(--color-border);
	}

	.form-actions {
		display: flex;
		justify-content: flex-end;
		gap: 6px;
		padding-top: 4px;
	}

	.divider {
		height: 1px;
		background-color: var(--color-border);
		opacity: 0.5;
		margin: 2px 0;
	}

	.tunnels-scroll {
		display: flex;
		flex-direction: column;
		gap: 2px;
		overflow-y: auto;
	}

	.tunnel-row {
		display: flex;
		align-items: center;
		gap: 2px;
	}

	.tunnel-row :global(.tunnel-card) {
		flex: 1;
		min-width: 0;
	}

	.row-action {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		flex-shrink: 0;
		padding: 0;
		border: none;
		border-radius: 4px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition:
			background-color var(--duration-default) var(--ease-default),
			color var(--duration-default) var(--ease-default);
	}

	.row-action:disabled {
		opacity: 0.4;
		cursor: default;
	}

	.row-action:hover:not(:disabled) {
		background-color: var(--color-surface-active);
		color: var(--color-text-primary);
	}

	.delete-btn:hover:not(:disabled) {
		color: var(--color-danger);
	}

	.row-action:active:not(:disabled) {
		transform: scale(0.92);
	}

	.loading-state {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 8px;
		padding: 16px 0;
	}

	.loading-text {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.empty-state {
		margin: 0;
		padding: 12px 4px;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		opacity: 0.7;
		text-align: center;
	}

	.spinner {
		display: inline-block;
		width: 14px;
		height: 14px;
		border: 2px solid var(--color-border);
		border-top-color: var(--color-accent);
		border-radius: 50%;
		animation: spin 0.6s linear infinite;
	}

	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}
</style>
