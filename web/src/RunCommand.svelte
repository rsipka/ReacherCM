<!--
	Run one command on several SSH sessions without opening tabs, as the
	app's "Run a command" on tagged sessions (RunOnTagged.svelte): each
	session's own route and saved login, a few at a time, each answer shown
	as it comes. Each row is the session picked in its own vault, and shows
	where it runs. A tag that reads as production asks to type its name
	first. A host key this browser (or the session) does not know yet is not
	accepted here: open the session once in a tab. Sessions the command never
	reached can simply run again; one whose answer was lost (stopped, timed
	out, connection dropped) may have run it, so running it again is asked first.
-->
<script lang="ts">
	import { onDestroy } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import { hasTag } from '#lib/sessions/tags.js';
	import { agents as listAgents, hostPort, savedLogin, SshError, type Agent } from './lib/ssh';
	import { Cancelled, defaultPort, open as openRoute, plan as planRoute, type Found, type Hop, type Lookup } from './lib/route';
	import type { Picked } from './lib/tree';

	interface Props {
		picked: Picked[];
		/** The tag they share; '' for the selected sessions. */
		tag: string;
		/** The picked session as saved in its own vault. */
		foundOf: (p: Picked) => Found;
		/** Sessions a route names, its own vault's first. */
		lookupFrom: (vault: Picked['vault']) => Lookup;
		onclose: () => void;
	}
	let { picked, tag, foundOf, lookupFrom, onclose }: Props = $props();

	/** failed: it ran and exited non-zero; notsent: the command never got to
	 *  the server; unknown: it was sent, but no answer came back. */
	type State = 'waiting' | 'running' | 'done' | 'failed' | 'notsent' | 'unknown';
	interface Row {
		p: Picked;
		state: State;
		exitCode?: number;
		output?: string;
		error?: string;
		millis?: number;
		shown: boolean;
	}

	let command = $state('');
	let parallel = $state(4);
	let typed = $state('');
	// svelte-ignore state_referenced_locally
	let rows = $state<Row[]>(picked.map((p) => ({ p, state: 'waiting', shown: false })));
	let running = $state(false);
	let abort: AbortController | null = null;

	/** Sessions whose route names no Reacher Link agent: one is picked here. */
	// svelte-ignore state_referenced_locally
	const needAgent = picked.some((p) => {
		try {
			return !planRoute(foundOf(p), lookupFrom(p.vault)).agent;
		} catch {
			return false;
		}
	});
	let agentList = $state<Agent[]>([]);
	let agent = $state('');
	let agentError = $state('');
	if (needAgent) {
		listAgents()
			.then((list) => {
				agentList = list;
				agent = list.find((a) => a.online)?.id ?? '';
				if (!list.length) agentError = t('web.ssh_no_agents');
			})
			.catch((e) => (agentError = e instanceof SshError ? t(e.key, e.params) : String(e)));
	}

	/** Production by its tag, or because one of the sessions says so. */
	const PROD = ['production', 'prod'];
	const production = $derived(PROD.some((p) => hasTag([tag], p) || picked.some((x) => hasTag(x.session.tags, p))));
	const confirmName = $derived(tag && PROD.some((p) => hasTag([tag], p)) ? tag : (PROD.find((p) => picked.some((x) => hasTag(x.session.tags, p))) ?? tag));
	const ready = $derived(!!command.trim() && !running && (!production || typed.trim() === confirmName) && (!needAgent || !!agent));

	function message(e: unknown): string {
		if (e instanceof SshError) return t(e.key, e.params);
		const text = e instanceof Error ? e.message : String(e);
		if (text === 'run_idle') return t('web.run_idle');
		if (text.startsWith('stopped:')) return t('web.run_stopped');
		return text.startsWith('not_sent:') ? text.slice(9).trim() : text;
	}

	async function runOne(row: Row, cmd: string, signal: AbortSignal): Promise<void> {
		row.state = 'running';
		const started = Date.now();
		const found = foundOf(row.p);
		const lookup = lookupFrom(row.p.vault);
		let chain: Awaited<ReturnType<typeof openRoute>>['chain'] | null = null;
		/** The command left for the server: from here a failure leaves its outcome unknown. */
		let sent = false;
		try {
			const plan = planRoute(found, lookup);
			const via = plan.agent?.id ?? agent;
			if (!via) throw new SshError('web.ssh_no_agents');
			const raw = found.raw;
			const port = defaultPort({ ...raw, kind: 'ssh' });
			const target: Hop = { label: raw.name || hostPort(raw.host ?? '', port), host: raw.host ?? '', port, login: savedLogin(raw, found.credentials, found.folders), session: raw };
			const opened = await openRoute(
				plan,
				via,
				target,
				{
					progress: () => {},
					hostKey: (hop) => Promise.reject(new SshError('web.run_hostkey', { host: hop.label })),
					login: (hop) => Promise.reject(new SshError('web.run_no_login', { host: hop.label }))
				},
				{ unreadable: t('web.ssh_key_unreadable'), failed: t('web.ssh_auth_failed') },
				signal
			);
			chain = opened.chain;
			const stop = new Promise<string>((resolve) => {
				if (signal.aborted) resolve('cancelled');
				signal.addEventListener('abort', () => resolve('cancelled'), { once: true });
			});
			sent = true;
			const out = JSON.parse(await chain.last!.exec(cmd, stop)) as { exitCode: number | null; exitSignal: string | null; stdout: string; stderr: string };
			row.output = [out.stdout, out.stderr].filter((x) => x.trim()).join(out.stdout && out.stderr ? '\n' : '');
			if (typeof out.exitCode === 'number') {
				row.exitCode = out.exitCode;
				row.error = undefined;
				row.state = out.exitCode === 0 ? 'done' : 'failed';
			} else if (out.exitSignal) {
				// Ended by a signal: it ran.
				row.error = t('web.run_signal', { signal: out.exitSignal });
				row.state = 'failed';
			} else {
				// Closed without saying how it ended: it may have run.
				row.error = t('web.run_unknown', { reason: t('web.run_no_exit') });
				row.state = 'unknown';
			}
		} catch (e) {
			const text = e instanceof Cancelled ? t('web.run_stopped') : message(e);
			// The SSH channel never opened: the server got no command.
			const unsent = !sent || (e instanceof Error && e.message.startsWith('not_sent:'));
			row.state = unsent ? 'notsent' : 'unknown';
			row.error = unsent ? text : t('web.run_unknown', { reason: text });
		} finally {
			row.millis = Date.now() - started;
			await chain?.close();
		}
	}

	async function run(which: Row[]): Promise<void> {
		const cmd = command.trim();
		if (!cmd || !which.length) return;
		running = true;
		const controller = new AbortController();
		abort = controller;
		for (const r of which) {
			r.state = 'waiting';
			r.output = r.error = undefined;
			r.exitCode = r.millis = undefined;
		}
		const queue = [...which];
		const worker = async () => {
			while (queue.length && !controller.signal.aborted) await runOne(queue.shift()!, cmd, controller.signal);
		};
		await Promise.all(Array.from({ length: Math.max(1, Math.min(parallel, which.length)) }, worker));
		running = false;
		if (abort === controller) abort = null;
	}

	/** Safe to run again: they never got it, or it ran and failed. */
	const failed = $derived(rows.filter((r) => r.state === 'failed' || r.state === 'notsent'));
	/** It may have run there: running again needs a second yes. */
	const unknown = $derived(rows.filter((r) => r.state === 'unknown'));
	const done = $derived(rows.filter((r) => r.state === 'done').length);
	/** A run that would resend to rows whose outcome is unknown, waiting for a second yes. */
	let pending = $state<{ rows: Row[]; command: string; agent: string } | null>(null);
	const pendingUnknown = $derived(pending ? pending.rows.filter((r) => r.state === 'unknown').length : 0);
	/** While a run waits for its second yes, what it would run stays as shown. */
	const locked = $derived(running || !!pending);

	/** Every way of running (Run, Ctrl+Enter, the retry buttons) comes here:
	 *  rows that may already have run it are only run again after asking. */
	function request(which: Row[]) {
		if (!ready || !which.length) return;
		if (which.some((r) => r.state === 'unknown')) {
			pending = { rows: which, command: command.trim(), agent };
			return;
		}
		pending = null;
		void run(which);
	}

	function runPending() {
		const p = pending;
		pending = null;
		// The fields are locked while asking; anything else is not what was confirmed.
		const which = p && p.command === command.trim() && p.agent === agent ? p.rows : null;
		if (which && ready) void run(which);
	}

	/** Where a row runs: user@host:port, so the target is plain before running. */
	function where(p: Picked): string {
		const raw = foundOf(p).raw;
		const login = savedLogin(raw, p.vault.credentials, foundOf(p).folders).username;
		const port = defaultPort({ ...raw, kind: 'ssh' });
		const at = hostPort(raw.host ?? '', port);
		return login ? `${login}@${at}` : at;
	}

	function stop() {
		abort?.abort();
	}

	function close() {
		stop();
		onclose();
	}

	onDestroy(stop);

	let copied = $state(false);
	async function copyAll() {
		const text = rows
			.filter((r) => r.state !== 'waiting' && r.state !== 'running')
			.map((r) => `### ${r.p.session.name} (${r.error ? r.error : t('tags.run_exit', { code: String(r.exitCode ?? -1) })})\n${r.output ?? ''}`)
			.join('\n\n');
		try {
			await navigator.clipboard.writeText(text);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch {
			// The browser refused the clipboard; the output stays on screen.
		}
	}
</script>

<div class="editor card run">
	<h2>{tag ? t('tags.run_title', { tag }) : t('tags.menu_run')}</h2>
	<p class="hint">{t('tags.run_hint', { count: String(picked.length) })}</p>
	<!-- svelte-ignore a11y_autofocus -->
	<textarea
		class="command"
		rows="3"
		spellcheck="false"
		autocapitalize="off"
		autofocus
		placeholder="uptime"
		bind:value={command}
		disabled={locked}
		onkeydown={(e) => {
			if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) request(rows);
		}}
	></textarea>
	<div class="options">
		<label>
			{t('tags.run_parallel')}
			<select bind:value={parallel} disabled={locked}>
				{#each [1, 2, 4, 8] as n (n)}<option value={n}>{n}</option>{/each}
			</select>
		</label>
		{#if needAgent && agentList.length}
			<label>
				{t('web.run_agent')}
				<select bind:value={agent} disabled={locked}>
					{#each agentList as a (a.id)}<option value={a.id} disabled={!a.online}>{a.name}{a.online ? '' : ` · ${t('web.ssh_agent_offline')}`}</option>{/each}
				</select>
			</label>
		{/if}
		{#if production}
			<label class="type">
				{t('confirm.type_to_confirm', { name: confirmName })}
				<input bind:value={typed} spellcheck="false" autocomplete="off" disabled={locked} />
			</label>
		{/if}
	</div>
	{#if agentError}<p class="error" role="alert">{agentError}</p>{/if}
	{#if pending && pendingUnknown && !running}
		<div class="warn" role="alert">
			<span>{t('web.run_retry_unknown_confirm', { total: String(pending.rows.length), count: String(pendingUnknown) })}</span>
			<button class="danger" disabled={!ready} onclick={runPending}>{t('web.run_again_anyway')}</button>
			<button onclick={() => (pending = null)}>{t('web.cancel')}</button>
		</div>
	{/if}
	<ul class="results">
		{#each rows as row (row.p.vault.id + row.p.session.id)}
			<li class="result {row.state}">
				<button type="button" class="line" disabled={!row.output && !row.error} onclick={() => (row.shown = !row.shown)}>
					<span class="state" aria-hidden="true">{#if row.state === 'running'}⟳{:else if row.state === 'done'}✓{:else if row.state === 'unknown'}?{:else if row.state === 'failed' || row.state === 'notsent'}✕{:else}·{/if}</span>
					<span class="name">{row.p.session.name}</span>
					<span class="where">{where(row.p)}</span>
					<span class="status">
						{#if row.error}{row.error}{:else if row.exitCode !== undefined}{t('tags.run_exit', { code: String(row.exitCode) })} · {((row.millis ?? 0) / 1000).toFixed(1)} s{:else if row.state === 'running'}{t('tags.run_running')}{/if}
					</span>
				</button>
				{#if row.shown && (row.output || row.error)}
					<pre class="output">{row.output || row.error}</pre>
				{/if}
			</li>
		{/each}
	</ul>
	<div class="row">
		{#if done + failed.length + unknown.length > 0}
			<span class="summary">{t('tags.run_summary', { ok: String(done), failed: String(failed.length + unknown.length) })}</span>
			<button onclick={() => void copyAll()}>{copied ? t('tags.run_copied') : t('tags.run_copy')}</button>
		{/if}
		{#if running}
			<button onclick={stop}>{t('tags.run_stop')}</button>
		{:else}
			{#if failed.length > 0}
				<button disabled={!ready || !!pending} onclick={() => request(failed)}>{t('tags.run_retry', { count: String(failed.length) })}</button>
			{/if}
			{#if unknown.length > 0}
				<button disabled={!ready || !!pending} onclick={() => request(unknown)}>{t('web.run_retry_unknown', { count: String(unknown.length) })}</button>
			{/if}
		{/if}
		<button class="primary" disabled={!ready || !!pending} onclick={() => request(rows)}>{t('tags.run_button', { count: String(rows.length) })}</button>
		<button onclick={close}>{t('web.close')}</button>
	</div>
</div>

<style>
	h2,
	p {
		margin: 0;
	}
	.hint {
		font-size: 12px;
		color: var(--text-2);
	}
	.command {
		font-family: ui-monospace, monospace;
		resize: vertical;
	}
	.options {
		display: flex;
		flex-wrap: wrap;
		gap: 12px;
		align-items: center;
		font-size: 12px;
		color: var(--text-2);
	}
	.options label {
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.options select {
		width: auto;
	}
	.results {
		list-style: none;
		margin: 0;
		padding: 0;
		max-height: 320px;
		overflow-y: auto;
		border-top: 1px solid var(--border);
	}
	.result {
		border-bottom: 1px solid var(--border);
	}
	.line {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 4px;
		border: none;
		background: transparent;
		color: inherit;
		font-size: 12px;
		text-align: left;
		cursor: pointer;
	}
	.line:disabled {
		cursor: default;
		opacity: 1;
	}
	.state {
		width: 1em;
		text-align: center;
		color: var(--text-2);
	}
	.done .state {
		color: var(--color-success, #2f855a);
	}
	.failed .state,
	.failed .status,
	.notsent .state,
	.notsent .status {
		color: var(--danger);
	}
	.unknown .state,
	.unknown .status {
		color: var(--color-warning, #b7791f);
	}
	.where {
		color: var(--text-2);
		font-family: ui-monospace, monospace;
		font-size: 11px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.warn {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		padding: 8px;
		border: 1px solid var(--color-warning, #b7791f);
		border-radius: 6px;
		font-size: 12px;
	}
	.warn span {
		flex: 1 1 260px;
	}
	.warn button {
		width: auto;
	}
	.warn .danger {
		color: var(--danger);
	}
	.name {
		font-weight: 500;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.status {
		margin-left: auto;
		color: var(--text-2);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		max-width: 55%;
	}
	.output {
		margin: 0 0 6px 20px;
		padding: 6px 8px;
		max-height: 200px;
		overflow: auto;
		font-size: 11px;
		background: var(--bg-3, rgba(127, 127, 127, 0.12));
		border-radius: 4px;
		white-space: pre-wrap;
		word-break: break-word;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	.summary {
		margin-right: auto;
		font-size: 12px;
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
		font-size: 12px;
	}
</style>
