<script lang="ts">
	/**
	 * Run one command on every SSH session with a tag, without opening tabs:
	 * a few at a time, each answer shown as it comes, failed ones can be
	 * run again. A tag that reads as production asks to type its name first.
	 */
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import TagMarkers from './TagMarkers.svelte';
	import { sessionRunCommand, type SessionConfig } from '#lib/ipc/sessions.js';
	import { hasTag } from '#lib/sessions/tags.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';

	interface Props {
		open: boolean;
		tag: string;
		sessions: SessionConfig[];
		/** The title, when the sessions come from a search, not a tag. */
		title?: string;
		onclose: () => void;
	}

	let { open, tag, sessions, title, onclose }: Props = $props();

	type State = 'waiting' | 'running' | 'done' | 'failed';
	interface Row {
		session: SessionConfig;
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
	let rows = $state<Row[]>([]);
	let running = $state(false);
	let cancelled = false;

	/** Production by its tag, or because one of the sessions says so. */
	let production = $derived(['production', 'prod'].some((p) => hasTag([tag], p) || sessions.some((s) => hasTag(s.tags, p))));
	/** What to type first: the tag, or for a search the production tag
	 *  its sessions carry. */
	let confirmName = $derived(title ? (['production', 'prod'].find((p) => sessions.some((s) => hasTag(s.tags, p))) ?? tag) : tag);
	let ready = $derived(!!command.trim() && !running && (!production || typed.trim() === confirmName));

	$effect(() => {
		if (open) {
			rows = sessions.map((session) => ({ session, state: 'waiting' as State, shown: false }));
			typed = '';
		}
	});

	async function runOne(row: Row, cmd: string): Promise<void> {
		row.state = 'running';
		try {
			const r = await sessionRunCommand(row.session.id, cmd);
			row.exitCode = r.exitCode;
			row.millis = r.millis;
			row.output = [r.stdout, r.stderr].filter((x) => x.trim()).join(r.stdout && r.stderr ? '\n' : '');
			row.error = undefined;
			row.state = r.exitCode === 0 ? 'done' : 'failed';
		} catch (e) {
			row.error = String(e);
			row.state = 'failed';
		}
	}

	async function run(which: Row[]): Promise<void> {
		const cmd = command.trim();
		if (!cmd || !which.length) return;
		running = true;
		cancelled = false;
		for (const r of which) {
			r.state = 'waiting';
			r.output = r.error = undefined;
			r.exitCode = r.millis = undefined;
		}
		const queue = [...which];
		const worker = async () => {
			while (queue.length && !cancelled) await runOne(queue.shift()!, cmd);
		};
		await Promise.all(Array.from({ length: Math.max(1, Math.min(parallel, which.length)) }, worker));
		running = false;
	}

	let failed = $derived(rows.filter((r) => r.state === 'failed'));
	let done = $derived(rows.filter((r) => r.state === 'done').length);

	function stop(): void {
		cancelled = true;
	}

	async function copyAll(): Promise<void> {
		const text = rows
			.filter((r) => r.state === 'done' || r.state === 'failed')
			.map((r) => `### ${r.session.name} (${r.error ? r.error : t('tags.run_exit', { code: String(r.exitCode ?? -1) })})\n${r.output ?? ''}`)
			.join('\n\n');
		try {
			await navigator.clipboard.writeText(text);
			addToast(t('tags.run_copied'), 'success');
		} catch (e) {
			addToast(String(e), 'error');
		}
	}
</script>

<Modal {open} onclose={() => { stop(); onclose(); }} title={title ?? t('tags.run_title', { tag })} maxWidth="720px">
	<div class="run">
		<p class="hint">{t('tags.run_hint', { count: String(sessions.length) })}</p>
		<textarea
			class="command"
			rows="3"
			spellcheck="false"
			autocapitalize="off"
			placeholder="uptime"
			bind:value={command}
			disabled={running}
			onkeydown={(e) => {
				if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && ready) void run(rows);
			}}
		></textarea>
		<div class="options">
			<label>
				{t('tags.run_parallel')}
				<select bind:value={parallel} disabled={running}>
					{#each [1, 2, 4, 8] as n (n)}<option value={n}>{n}</option>{/each}
				</select>
			</label>
			{#if production}
				<label class="type">
					{t('confirm.type_to_confirm', { name: confirmName })}
					<input bind:value={typed} spellcheck="false" autocomplete="off" disabled={running} />
				</label>
			{/if}
		</div>

		<ul class="results">
			{#each rows as row (row.session.id)}
				<li class="result {row.state}">
					<button type="button" class="line" disabled={!row.output && !row.error} onclick={() => (row.shown = !row.shown)}>
						<span class="state" aria-hidden="true">
							{#if row.state === 'running'}⟳{:else if row.state === 'done'}✓{:else if row.state === 'failed'}✕{:else}·{/if}
						</span>
						<span class="name">{row.session.name}</span>
						<TagMarkers tags={row.session.tags} vaultId={row.session.vault_id ?? null} />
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
	</div>
	{#snippet actions()}
		{#if done + failed.length > 0}
			<span class="summary">{t('tags.run_summary', { ok: String(done), failed: String(failed.length) })}</span>
			<Button variant="ghost" onclick={() => void copyAll()}>{t('tags.run_copy')}</Button>
		{/if}
		{#if running}
			<Button variant="ghost" onclick={stop}>{t('tags.run_stop')}</Button>
		{:else if failed.length > 0}
			<Button variant="ghost" disabled={!ready} onclick={() => void run(failed)}>{t('tags.run_retry', { count: String(failed.length) })}</Button>
		{/if}
		<Button variant="primary" disabled={!ready} onclick={() => void run(rows)}>{t('tags.run_button', { count: String(rows.length) })}</Button>
	{/snippet}
</Modal>

<style>
	.run {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.hint {
		margin: 0;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	.command,
	select,
	input {
		font-family: var(--font-mono, monospace);
		font-size: var(--text-sm, 0.8125rem);
		color: var(--color-text-primary);
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: 6px;
		padding: 6px 8px;
	}

	.command {
		resize: vertical;
	}

	.options {
		display: flex;
		flex-wrap: wrap;
		gap: 12px;
		align-items: center;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	.options label {
		display: flex;
		align-items: center;
		gap: 6px;
	}

	.results {
		list-style: none;
		margin: 0;
		padding: 0;
		max-height: 320px;
		overflow-y: auto;
		border-top: 1px solid var(--color-border);
	}

	.result {
		border-bottom: 1px solid var(--color-border);
	}

	.line {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 4px;
		border: none;
		background: transparent;
		color: var(--color-text-primary);
		font: inherit;
		font-size: var(--text-xs);
		text-align: left;
		cursor: pointer;
	}

	.line:disabled {
		cursor: default;
	}

	.state {
		width: 1em;
		text-align: center;
		color: var(--color-text-tertiary);
	}

	.done .state {
		color: var(--color-success);
	}

	.failed .state,
	.failed .status {
		color: var(--color-danger);
	}

	.name {
		font-weight: 500;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.status {
		margin-left: auto;
		color: var(--color-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		max-width: 50%;
	}

	.output {
		margin: 0 0 6px 20px;
		padding: 6px 8px;
		max-height: 200px;
		overflow: auto;
		font-size: var(--text-2xs);
		background: var(--color-bg-elevated);
		border-radius: 4px;
		white-space: pre-wrap;
		word-break: break-word;
	}

	.summary {
		margin-right: auto;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}
</style>
