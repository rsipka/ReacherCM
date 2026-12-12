<script lang="ts">
	/**
	 * A Proxmox Backup Server tab's Jobs page: the scheduled garbage
	 * collection, prune, verify and sync jobs, with their schedule, how the
	 * last run went (its log opens from there) and the next run. Any job can
	 * be run now.
	 */
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { pbsJobs, pbsRunJob, proxmoxTaskLog, PBS_NODE, type PbsJob, type PbsJobKind, type ProxmoxTaskLog } from '#lib/ipc/proxmox.js';
	import Button from '#lib/components/shared/Button.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import { when, proxmoxError } from './proxmox-format.js';

	interface Props {
		connectionId: string;
		/** Bumped to read the list again. */
		refresh: number;
		/** The tab is in view: the list reads on. */
		active: boolean;
	}

	let { connectionId, refresh, active }: Props = $props();

	const LIST_MS = 15_000;
	const LOG_MS = 2_000;
	const KINDS: PbsJobKind[] = ['gc', 'prune', 'verify', 'sync'];

	let jobs = $state<PbsJob[] | null>(null);
	let error = $state<string | null>(null);
	let busy = $state(false);

	/** The job whose last run's log is open. */
	let open = $state<PbsJob | null>(null);
	let log = $state<ProxmoxTaskLog | null>(null);
	let lines = $state<string[]>([]);
	let logError = $state<string | null>(null);

	let byKind = $derived(KINDS.map((kind) => ({ kind, list: (jobs ?? []).filter((j) => j.kind === kind) })).filter((g) => g.list.length));

	async function load(): Promise<void> {
		try {
			jobs = await pbsJobs(connectionId);
			error = null;
		} catch (err) {
			error = proxmoxError(err);
		}
	}

	async function runNow(job: PbsJob): Promise<void> {
		busy = true;
		try {
			await pbsRunJob(connectionId, job.kind, job.id);
			addToast(t('proxmox.task_started', { action: t(`proxmox.pbs_job_${job.kind}`), guest: job.id }), 'success');
			await load();
		} catch (err) {
			addToast(proxmoxError(err), 'error');
		} finally {
			busy = false;
		}
	}

	/** Bad, warned or fine: the last run's state as a colour. */
	function outcome(state: string | null): 'ok' | 'warn' | 'bad' | 'none' {
		if (!state) return 'none';
		if (state === 'OK') return 'ok';
		if (state.startsWith('WARNINGS')) return 'warn';
		return 'bad';
	}

	async function readLog(): Promise<void> {
		const job = open;
		if (!job?.lastUpid) return;
		try {
			const next = await proxmoxTaskLog(connectionId, job.lastUpid.split(':')[1] ?? PBS_NODE, job.lastUpid, log?.next ?? 0);
			if (open !== job) return;
			lines = [...lines, ...next.lines];
			log = next;
			logError = null;
		} catch (err) {
			logError = proxmoxError(err);
		}
	}

	function showLog(job: PbsJob): void {
		open = job;
		log = null;
		lines = [];
		logError = null;
		void readLog();
	}

	$effect(() => {
		void refresh;
		void connectionId;
		void load();
	});

	$effect(() => {
		if (!active) return;
		const timer = setInterval(() => {
			if (!busy && document.visibilityState === 'visible') void load();
		}, LIST_MS);
		return () => clearInterval(timer);
	});

	$effect(() => {
		if (!open || (log && !log.running)) return;
		const timer = setInterval(() => void readLog(), LOG_MS);
		return () => clearInterval(timer);
	});
</script>

{#if error}<p class="note error">{error}</p>{/if}
{#if !jobs && !error}<p class="note">{t('proxmox.loading')}</p>{/if}
{#if jobs && jobs.length === 0}<p class="note">{t('proxmox.pbs_no_jobs')}</p>{/if}

{#each byKind as g (g.kind)}
	<section class="group">
		<h3>{t(`proxmox.pbs_jobs_${g.kind}`)}</h3>
		<div class="table-box">
			<table>
				<thead>
					<tr>
						<th>{g.kind === 'gc' ? t('proxmox.pbs_datastore') : t('proxmox.pbs_job')}</th>
						<th class="hide-narrow">{t('proxmox.pbs_schedule')}</th>
						<th>{t('proxmox.pbs_last_run')}</th>
						<th class="hide-narrow">{t('proxmox.pbs_next_run')}</th>
						<th></th>
					</tr>
				</thead>
				<tbody>
					{#each g.list as job (job.id)}
						{@const o = outcome(job.lastState)}
						<tr>
							<td class="wide">
								<span class="strong">{job.id}</span>
								{#if job.kind !== 'gc'}<span class="dim">{[job.store, job.ns].filter(Boolean).join(' · ')}</span>{/if}
								{#if job.disabled}<span class="tag">{t('proxmox.pbs_job_disabled')}</span>{/if}
								{#if job.detail || job.comment}<div class="dim">{[job.detail, job.comment].filter(Boolean).join(' · ')}</div>{/if}
							</td>
							<td class="hide-narrow mono">{job.schedule ?? t('proxmox.pbs_no_schedule')}</td>
							<td>
								{#if job.lastState || job.lastEnd}
									<button type="button" class="link" disabled={!job.lastUpid} onclick={() => showLog(job)} title={job.lastUpid ? t('proxmox.pbs_show_log') : ''}>
										<span class="status {o}">{job.lastState ?? '—'}</span>
										<span class="dim">{when(job.lastEnd)}</span>
									</button>
								{:else}
									<span class="dim">{t('proxmox.pbs_never_ran')}</span>
								{/if}
							</td>
							<td class="hide-narrow">{job.nextRun ? when(job.nextRun) : '—'}</td>
							<td class="r">
								<Button variant="ghost" size="sm" disabled={busy} onclick={() => void runNow(job)}>{t('proxmox.pbs_run_now')}</Button>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</section>
{/each}

<Modal open={open !== null} onclose={() => (open = null)} title={open ? `${t(`proxmox.pbs_job_${open.kind}`)} ${open.id}` : ''} maxWidth="760px">
	{#if open}
		<div class="log-box">
			{#if log && !log.running}
				<span class="status {outcome(log.exitstatus ?? 'OK')}">{log.exitstatus ?? 'OK'}</span>
			{:else if log?.running}
				<span class="dim">{t('proxmox.task_running')}</span>
			{/if}
			{#if logError}<p class="note error">{logError}</p>{/if}
			<pre class="log">{lines.join('\n')}</pre>
		</div>
	{/if}
</Modal>

<style>
	.group {
		display: flex;
		flex-direction: column;
		gap: 6px;
		max-width: 960px;
	}
	h3 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--color-text-secondary);
	}
	.table-box {
		border: 1px solid var(--color-border);
		border-radius: 8px;
		overflow-x: auto;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		font-size: 13px;
	}
	th {
		text-align: left;
		font-weight: 500;
		font-size: 12px;
		color: var(--color-text-tertiary);
		padding: 6px 10px;
		border-bottom: 1px solid var(--color-border);
		white-space: nowrap;
	}
	td {
		padding: 6px 10px;
		border-top: 1px solid var(--color-border);
		white-space: nowrap;
		vertical-align: middle;
	}
	td.wide {
		width: 100%;
		white-space: normal;
	}
	.r {
		text-align: right;
	}
	.strong {
		font-weight: 600;
		margin-right: 6px;
	}
	.mono {
		font-family: var(--font-mono, monospace);
		font-size: 12px;
	}
	.dim {
		color: var(--color-text-tertiary);
		font-size: 12px;
	}
	.tag {
		display: inline-block;
		font-size: 11px;
		padding: 0 6px;
		margin-left: 6px;
		border-radius: 999px;
		background: var(--color-surface-sunken, rgba(127, 127, 127, 0.12));
		color: var(--color-text-secondary);
	}
	.link {
		display: inline-flex;
		flex-direction: column;
		align-items: flex-start;
		background: none;
		border: none;
		padding: 0;
		color: inherit;
		font: inherit;
		cursor: pointer;
		text-align: left;
	}
	.link:disabled {
		cursor: default;
	}
	.status {
		font-size: 12px;
		max-width: 320px;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.status.ok {
		color: var(--color-success, #2e9d5b);
	}
	.status.warn {
		color: var(--color-warning, #d99a1e);
	}
	.status.bad {
		color: var(--color-danger, #d64545);
	}
	.note {
		margin: 0;
		font-size: 13px;
		color: var(--color-text-secondary);
	}
	.note.error {
		color: var(--color-danger);
		white-space: pre-wrap;
	}
	.log-box {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.log {
		margin: 0;
		max-height: 60vh;
		overflow: auto;
		font-family: var(--font-mono, monospace);
		font-size: 12px;
		white-space: pre-wrap;
		word-break: break-word;
		background: var(--color-bg-secondary, rgba(127, 127, 127, 0.06));
		border: 1px solid var(--color-border);
		border-radius: 6px;
		padding: 8px 10px;
	}
	@media (max-width: 640px) {
		.hide-narrow {
			display: none;
		}
	}
</style>
