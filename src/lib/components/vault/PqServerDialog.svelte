<!--
	Post-quantum SSH on the server an SSH tab is connected to: what its sshd
	offers now, and (Debian and Ubuntu) limiting it to the post-quantum
	hybrids with a drop-in in /etc/ssh/sshd_config.d.

	Changing the server goes step by step over the open connection, which a
	reload of sshd keeps: write and test (sshd -t, sshd -T), reload, a
	self-test on the server, then a fresh login from here with post-quantum
	key exchange only. When a step after the reload fails, the change is
	taken back over this same connection. See src-tauri/src/ssh/pq_server.rs.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import type { Tab } from '#lib/state/tabs.svelte.js';
	import { sshConnect, sshConnectionAlgorithms, sshDisconnect } from '#lib/ipc/ssh.js';
	import {
		PQ_DROP_IN,
		manualCommands,
		sshPqServerApply,
		sshPqServerCheck,
		sshPqServerKeep,
		sshPqServerRevert,
		sshPqServerVerify,
		type PqServerReport
	} from '#lib/ipc/pqServer.js';
	import { isPqKex } from '#lib/utils/pqc.js';
	import { PQ_ONLY_LINES, algorithmKeyword } from '#lib/utils/sshAlgorithms.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		tab: Tab;
		onclose: () => void;
	}
	let { tab, onclose }: Props = $props();

	const connectionId = $derived(tab.connectionId ?? '');
	const label = $derived(tab.sessionName || tab.title);

	let report = $state<PqServerReport | null>(null);
	let thisKex = $state<string | null>(null);
	let loading = $state(true);
	let error = $state<string | undefined>();
	let understood = $state(false);
	let confirming = $state(false);

	type StepState = 'waiting' | 'running' | 'ok' | 'failed' | 'skipped';
	interface Step {
		key: string;
		state: StepState;
		detail?: string;
	}
	/** The change in progress, or done: its steps as the dialog shows them. */
	let steps = $state<Step[] | null>(null);
	let outcome = $state<'applied' | 'reverted' | 'revert_failed' | 'failed' | null>(null);
	let busy = $derived(!!steps && !outcome);

	async function load(): Promise<void> {
		loading = true;
		error = undefined;
		try {
			const [r, a] = await Promise.all([sshPqServerCheck(connectionId), sshConnectionAlgorithms(connectionId).catch(() => null)]);
			report = r;
			thisKex = a?.kex ?? null;
		} catch (e) {
			error = String(e);
		} finally {
			loading = false;
		}
	}

	onMount(load);

	let canApply = $derived(!!report && report.blockers.length === 0 && !!report.proposed);
	/** Without sudo the app cannot write; the commands can still be pasted. */
	let onlyRootMissing = $derived(!!report?.proposed && report.blockers.length === 1 && report.blockers[0] === 'no_root');

	function stateLabel(r: PqServerReport): string {
		return t(`pqc.server_state_${r.state}`);
	}

	function set(key: string, state: StepState, detail?: string): void {
		const s = steps?.find((x) => x.key === key);
		if (s) {
			s.state = state;
			s.detail = detail;
		}
	}

	/** A login of our own, with post-quantum key exchange only, then closed. */
	async function freshLogin(): Promise<{ ok: boolean; detail: string }> {
		const from = tab.sshConnectParams;
		if (!from) return { ok: false, detail: t('pqc.server_no_params') };
		const lines = (from.sshOptions?.lines ?? []).filter((l) => algorithmKeyword(l) !== 'KexAlgorithms');
		const id = crypto.randomUUID();
		const params = {
			...from,
			id,
			tmux: null,
			x11Desktop: null,
			sessionLog: null,
			afterLogin: undefined,
			sshOptions: { ...(from.sshOptions ?? {}), lines: [...PQ_ONLY_LINES, ...lines] }
		};
		try {
			await sshConnect(params);
			const a = await sshConnectionAlgorithms(id).catch(() => null);
			if (a && !isPqKex(a.kex)) return { ok: false, detail: a.kex };
			return { ok: true, detail: a?.kex ?? '' };
		} catch (e) {
			return { ok: false, detail: String(e) };
		} finally {
			void sshDisconnect(id).catch(() => {});
		}
	}

	async function takeBack(): Promise<void> {
		set('revert', 'running');
		try {
			const r = await sshPqServerRevert(connectionId);
			set('revert', r.ok ? 'ok' : 'failed', r.ok ? undefined : stepError(r.code, r.detail));
			outcome = r.ok ? 'reverted' : 'revert_failed';
		} catch (e) {
			set('revert', 'failed', String(e));
			outcome = 'revert_failed';
		}
	}

	function stepError(code: string, detail: string): string {
		const known = ['test', 'override', 'reload', 'write', 'backup', 'no_dir', 'no_sshd', 'no_shell', 'no_answer'];
		const key = code.startsWith('blocked_') ? `pqc.blocker_${code.slice(8)}` : known.includes(code) ? `pqc.fail_${code}` : '';
		const words = key ? t(key) : code;
		return detail ? `${words}\n${detail}` : words;
	}

	async function apply(): Promise<void> {
		confirming = false;
		outcome = null;
		steps = [
			{ key: 'write', state: 'running' },
			{ key: 'selftest', state: 'waiting' },
			{ key: 'login', state: 'waiting' },
			{ key: 'revert', state: 'skipped' }
		];
		try {
			const r = await sshPqServerApply(connectionId);
			if (!r.ok) {
				// Nothing changed on the server: the script put the old file back.
				set('write', 'failed', stepError(r.code, r.detail));
				set('selftest', 'skipped');
				set('login', 'skipped');
				outcome = 'failed';
				return;
			}
			set('write', 'ok', r.code);
		} catch (e) {
			set('write', 'failed', String(e));
			set('selftest', 'skipped');
			set('login', 'skipped');
			outcome = 'failed';
			return;
		}

		set('selftest', 'running');
		const v = await sshPqServerVerify(connectionId).catch((e) => ({ ran: false, classicalRefused: false, pqAccepted: false, detail: String(e) }));
		if (!v.ran) {
			set('selftest', 'skipped', v.detail || t('pqc.server_selftest_skipped'));
		} else if (!v.pqAccepted) {
			set('selftest', 'failed', [t('pqc.server_selftest_pq_refused'), v.detail].filter(Boolean).join('\n'));
			set('login', 'skipped');
			await takeBack();
			return;
		} else {
			set('selftest', 'ok', v.classicalRefused ? t('pqc.server_selftest_ok') : t('pqc.server_selftest_classical_open'));
		}

		set('login', 'running');
		const login = await freshLogin();
		if (!login.ok) {
			set('login', 'failed', login.detail);
			await takeBack();
			return;
		}
		set('login', 'ok', login.detail);
		await sshPqServerKeep(connectionId).catch(() => {});
		outcome = 'applied';
		await load();
	}

	async function revertNow(): Promise<void> {
		steps = [{ key: 'revert', state: 'running' }];
		outcome = null;
		await takeBack();
		await load();
	}

	async function copyCommands(): Promise<void> {
		if (!report?.proposed) return;
		await writeText(manualCommands(report.proposed));
		addToast(t('pqc.server_commands_copied'), 'success');
	}

	const MARK: Record<StepState, string> = { waiting: '○', running: '…', ok: '✓', failed: '✗', skipped: '–' };
</script>

<Modal open title={t('pqc.server_title', { host: label })} maxWidth="680px" onclose={() => { if (!busy) onclose(); }} guarded={busy}>
	<div class="pqs">
		{#if loading && !report}
			<p class="muted">{t('pqc.server_checking')}</p>
		{:else if error}
			<p class="error" role="alert">{error}</p>
		{:else if report}
			{#if report.blockers.includes('no_shell')}
				<p class="muted">{t('pqc.blocker_no_shell')}</p>
			{:else}
				<dl class="facts">
					<dt>{t('pqc.server_this_connection')}</dt>
					<dd>
						{#if thisKex}
							<span class="mono">{thisKex}</span>
							<span class="chip" class:good={isPqKex(thisKex)} class:bad={!isPqKex(thisKex)}>{isPqKex(thisKex) ? t('pqc.tag_long') : t('pqc.not_pq')}</span>
						{:else}
							<span class="muted">{t('pqc.server_unknown')}</span>
						{/if}
					</dd>
					<dt>{t('pqc.server_system')}</dt>
					<dd>{[report.osId, report.osVersion].filter(Boolean).join(' ') || t('pqc.server_unknown')}{report.openssh ? ` · ${report.openssh.split(',')[0]}` : ''}</dd>
					<dt>{t('pqc.server_supports')}</dt>
					<dd>
						{#if report.pqSupported.length}
							{#each report.pqSupported as k (k)}<span class="mono kex">{k}</span>{/each}
						{:else}
							<span class="warn">{t('pqc.server_supports_none')}</span>
						{/if}
					</dd>
					<dt>{t('pqc.server_offers')}</dt>
					<dd>
						<span class="chip" class:good={report.state === 'pq_only'} class:bad={report.state === 'classical'}>{stateLabel(report)}</span>
						{#if report.effective}<div class="mono small">{report.effective.join(', ')}</div>{/if}
					</dd>
				</dl>

				{#if report.ours}
					<section class="box">
						<p class="muted">{t('pqc.server_ours', { file: PQ_DROP_IN })}</p>
						<pre class="mono">{report.ours}</pre>
					</section>
				{/if}

				{#each report.blockers.filter((b) => b !== 'no_shell') as b (b)}
					<p class="warn">{t(`pqc.blocker_${b}`)}</p>
				{/each}

				{#if report.proposed && !report.ours && report.state !== 'pq_only'}
					<section class="box">
						<p class="muted">{t('pqc.server_preview', { file: PQ_DROP_IN })}</p>
						<pre class="mono">{report.proposed}</pre>
						{#if report.setIn.length}
							<p class="muted small">{t('pqc.server_set_in', { files: report.setIn.join(', ') })}</p>
						{/if}
					</section>
					<p class="warn">{t('pqc.server_lockout_warning')}</p>
					<p class="muted small">{t('pqc.server_safety')}</p>
					{#if onlyRootMissing}
						<p class="muted">{t('pqc.server_manual')}</p>
					{/if}
				{/if}

				{#if steps}
					<ol class="steps">
						{#each steps.filter((s) => s.state !== 'skipped' || s.detail || s.key !== 'revert') as s (s.key)}
							<li class={s.state}>
								<span class="mark" aria-hidden="true">{MARK[s.state]}</span>
								<span>{t(`pqc.step_${s.key}`)}</span>
								{#if s.detail}<pre class="mono detail">{s.detail}</pre>{/if}
							</li>
						{/each}
					</ol>
					{#if outcome}
						<p class:ok-text={outcome === 'applied' || outcome === 'reverted'} class:error={outcome === 'revert_failed'} class:warn={outcome === 'failed'} role="status">
							{t(`pqc.outcome_${outcome}`, { file: PQ_DROP_IN })}
						</p>
					{/if}
				{/if}

				{#if confirming}
					<label class="confirm">
						<input type="checkbox" bind:checked={understood} />
						<span>{t('pqc.server_confirm')}</span>
					</label>
				{/if}
			{/if}
		{/if}
	</div>
	{#snippet actions()}
		{#if report?.ours && !busy}
			<Button variant="secondary" onclick={() => void revertNow()}>{t('pqc.server_revert')}</Button>
		{/if}
		{#if onlyRootMissing && !report?.ours}
			<Button variant="secondary" onclick={() => void copyCommands()}>{t('pqc.server_copy_commands')}</Button>
		{/if}
		<Button variant="ghost" onclick={() => void load()} disabled={loading || busy}>{t('pqc.server_recheck')}</Button>
		{#if canApply && !report?.ours && report?.state !== 'pq_only' && outcome !== 'applied'}
			{#if confirming}
				<Button variant="danger" onclick={() => void apply()} disabled={!understood || busy}>{t('pqc.server_apply')}</Button>
			{:else}
				<Button variant="primary" onclick={() => { confirming = true; understood = false; }} disabled={busy}>{t('pqc.server_apply_start')}</Button>
			{/if}
		{/if}
		<Button variant={canApply && !report?.ours ? 'ghost' : 'primary'} onclick={onclose} disabled={busy}>{t('common.close')}</Button>
	{/snippet}
</Modal>

<style>
	.pqs {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-width: 0;
	}

	.muted,
	.warn,
	.error,
	.ok-text {
		margin: 0;
		font-size: 0.8125rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.warn {
		color: var(--color-warning);
	}

	.error {
		color: var(--color-danger);
	}

	.ok-text {
		color: var(--color-success);
	}

	.small {
		font-size: 0.75rem;
	}

	.mono {
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
	}

	.facts {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: 6px 12px;
		margin: 0;
		font-size: 0.8125rem;
	}

	.facts dt {
		color: var(--color-text-secondary);
	}

	.facts dd {
		margin: 0;
		min-width: 0;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
		color: var(--color-text-primary);
		overflow-wrap: anywhere;
	}

	.facts dd .small {
		flex-basis: 100%;
		color: var(--color-text-secondary);
	}

	.chip {
		padding: 0 7px;
		border-radius: 999px;
		border: 1px solid var(--color-border);
		font-size: 0.6875rem;
		line-height: 18px;
		color: var(--color-text-secondary);
	}

	.chip.good {
		color: var(--color-success);
		border-color: color-mix(in srgb, var(--color-success) 45%, var(--color-border));
	}

	.chip.bad {
		color: var(--color-warning);
		border-color: color-mix(in srgb, var(--color-warning) 45%, var(--color-border));
	}

	.box {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 8px 10px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		background: var(--color-bg-primary);
	}

	pre {
		margin: 0;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--color-text-primary);
	}

	.steps {
		margin: 0;
		padding: 0;
		list-style: none;
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 0.8125rem;
	}

	.steps li {
		display: grid;
		grid-template-columns: 1.2em minmax(0, 1fr);
		gap: 0 6px;
		color: var(--color-text-primary);
	}

	.steps li.waiting,
	.steps li.skipped {
		color: var(--color-text-secondary);
	}

	.steps li.ok .mark {
		color: var(--color-success);
	}

	.steps li.failed .mark {
		color: var(--color-danger);
	}

	.steps .detail {
		grid-column: 2;
		color: var(--color-text-secondary);
	}

	.confirm {
		display: flex;
		gap: 8px;
		align-items: flex-start;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
	}

	.confirm input {
		margin-top: 3px;
	}
</style>
