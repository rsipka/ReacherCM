<script lang="ts">
	/**
	 * Prune on a Proxmox Backup Server: keep so many backups by each rule
	 * (last, hourly, daily...) and remove the rest. For one backup group the
	 * dialog first shows what would be kept and removed; for a whole
	 * datastore (or namespace) it starts a task.
	 */
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { pbsPruneGroup, pbsPruneStore, type PbsGroup, type PbsKeep, type PbsPruneItem } from '#lib/ipc/proxmox.js';
	import Button from '#lib/components/shared/Button.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import { when, proxmoxError } from './proxmox-format.js';

	interface Props {
		connectionId: string;
		/** What to prune: a group, or (null) every group of the datastore and namespace. */
		target: { store: string; ns: string; group: PbsGroup | null } | null;
		onclose: () => void;
		/** After a prune ran (or started). */
		ondone: () => void;
	}

	let { connectionId, target, onclose, ondone }: Props = $props();

	const RULES = ['last', 'hourly', 'daily', 'weekly', 'monthly', 'yearly'] as const;

	let keep = $state<PbsKeep>({ last: 3, hourly: null, daily: 7, weekly: 4, monthly: 6, yearly: null });
	let preview = $state<PbsPruneItem[] | null>(null);
	let error = $state<string | null>(null);
	let busy = $state(false);

	let anyRule = $derived(RULES.some((r) => (keep[r] ?? 0) > 0));
	let removing = $derived(preview ? preview.filter((p) => !p.keep).length : 0);
	let where = $derived(target ? [target.store, target.ns || null, target.group ? `${target.group.kind}/${target.group.id}` : null].filter(Boolean).join(' · ') : '');

	// A new target starts afresh (the rules stay as last set).
	$effect(() => {
		void target;
		preview = null;
		error = null;
	});

	function clean(): PbsKeep {
		const out = { ...keep };
		for (const r of RULES) {
			const n = Number(out[r]);
			out[r] = Number.isFinite(n) && n > 0 ? Math.floor(n) : null;
		}
		return out;
	}

	async function showPreview(): Promise<void> {
		const tg = target;
		if (!tg?.group) return;
		busy = true;
		try {
			preview = await pbsPruneGroup(connectionId, tg.store, tg.ns, tg.group.kind, tg.group.id, clean(), true);
			error = null;
		} catch (err) {
			error = proxmoxError(err);
		} finally {
			busy = false;
		}
	}

	async function prune(): Promise<void> {
		const tg = target;
		if (!tg) return;
		busy = true;
		try {
			if (tg.group) {
				const done = await pbsPruneGroup(connectionId, tg.store, tg.ns, tg.group.kind, tg.group.id, clean(), false);
				addToast(t('proxmox.pbs_prune_done', { count: String(done.filter((p) => !p.keep).length), group: `${tg.group.kind}/${tg.group.id}` }), 'success');
			} else {
				await pbsPruneStore(connectionId, tg.store, tg.ns, clean());
				addToast(t('proxmox.task_started', { action: t('proxmox.pbs_prune'), guest: tg.ns ? `${tg.store} · ${tg.ns}` : tg.store }), 'success');
			}
			ondone();
			onclose();
		} catch (err) {
			error = proxmoxError(err);
		} finally {
			busy = false;
		}
	}
</script>

<Modal open={target !== null} onclose={onclose} title={t('proxmox.pbs_prune_title')} maxWidth="520px" zIndex={110}>
	{#if target}
		<div class="dialog">
			<p class="dim">{where}</p>
			<p class="note">{target.group ? t('proxmox.pbs_prune_group_hint') : t('proxmox.pbs_prune_store_hint')}</p>
			<div class="rules">
				{#each RULES as r (r)}
					<label>
						<span>{t(`proxmox.pbs_keep_${r}`)}</span>
						<input type="number" min="0" step="1" inputmode="numeric" bind:value={keep[r]} oninput={() => (preview = null)} />
					</label>
				{/each}
			</div>
			{#if !anyRule}<p class="note warn">{t('proxmox.pbs_prune_no_rule')}</p>{/if}
			{#if error}<p class="note error">{error}</p>{/if}
			{#if preview}
				{#if preview.length === 0}
					<p class="note">{t('proxmox.snap_none')}</p>
				{:else}
					<p class="note">{t('proxmox.pbs_prune_summary', { keep: String(preview.length - removing), remove: String(removing) })}</p>
					<ul class="preview">
						{#each preview as p (p.time)}
							<li>
								<span>{when(p.time)}</span>
								{#if p.protected}<span class="tag">🛡 {t('proxmox.pbs_protected')}</span>{/if}
								<span class="spacer"></span>
								<span class={p.keep ? 'ok-text' : 'bad-text'}>{p.keep ? t('proxmox.pbs_prune_keep') : t('proxmox.pbs_prune_remove')}</span>
							</li>
						{/each}
					</ul>
				{/if}
			{/if}
			<div class="actions">
				<Button variant="ghost" size="sm" onclick={onclose}>{t('common.cancel')}</Button>
				{#if target.group}
					<Button variant="secondary" size="sm" disabled={busy || !anyRule} onclick={() => void showPreview()}>{t('proxmox.pbs_prune_preview')}</Button>
					<Button variant="danger" size="sm" disabled={busy || !anyRule || !preview || removing === 0} onclick={() => void prune()}>
						{preview ? t('proxmox.pbs_prune_remove_n', { count: String(removing) }) : t('proxmox.pbs_prune')}
					</Button>
				{:else}
					<Button variant="danger" size="sm" disabled={busy || !anyRule} onclick={() => void prune()}>{t('proxmox.pbs_prune')}</Button>
				{/if}
			</div>
		</div>
	{/if}
</Modal>

<style>
	.dialog {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.rules {
		display: grid;
		grid-template-columns: repeat(3, 1fr);
		gap: 8px 12px;
	}
	.rules label {
		display: flex;
		flex-direction: column;
		gap: 3px;
		font-size: 12px;
		color: var(--color-text-tertiary);
	}
	.rules input {
		padding: 6px 9px;
		border-radius: 6px;
		border: 1px solid var(--color-border);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 13px;
		min-width: 0;
	}
	.preview {
		list-style: none;
		margin: 0;
		padding: 0;
		border: 1px solid var(--color-border);
		border-radius: 8px;
		max-height: 260px;
		overflow-y: auto;
	}
	.preview li {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 5px 10px;
		font-size: 13px;
	}
	.preview li + li {
		border-top: 1px solid var(--color-border);
	}
	.spacer {
		flex: 1;
	}
	.tag {
		display: inline-block;
		font-size: 11px;
		padding: 0 6px;
		border-radius: 999px;
		background: var(--color-surface-sunken, rgba(127, 127, 127, 0.12));
		color: var(--color-text-secondary);
		white-space: nowrap;
	}
	.ok-text {
		color: var(--color-success, #2e9d5b);
	}
	.bad-text {
		color: var(--color-danger, #d64545);
	}
	.dim {
		color: var(--color-text-tertiary);
		font-size: 12px;
		margin: 0;
	}
	.note {
		margin: 0;
		font-size: 13px;
		color: var(--color-text-secondary);
	}
	.note.warn {
		color: var(--color-warning, #d99a1e);
	}
	.note.error {
		color: var(--color-danger);
		white-space: pre-wrap;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
		flex-wrap: wrap;
	}
	@media (max-width: 480px) {
		.rules {
			grid-template-columns: repeat(2, 1fr);
		}
	}
</style>
