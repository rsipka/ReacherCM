<!--
	Run X application: starts an X program on an SSH tab's connection
	without a shell, its windows coming here through X11 forwarding. Lists
	what was started from the tab, with Stop, and why a program ended when
	it ended badly. Recent commands are remembered per session on this
	device. See src-tauri/src/ssh/x11_apps.rs.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { listen } from '@tauri-apps/api/event';
	import { t } from '#lib/state/i18n.svelte.js';
	import type { Tab } from '#lib/state/tabs.svelte.js';
	import { sshX11AppStop, sshX11Apps, sshX11AppsClear, sshX11Run, sshX11Status, type XApp, type X11Status } from '#lib/ipc/ssh.js';
	import { endReason, remember } from '#lib/terminal/x11.js';
	import { openX11 } from '#lib/state/x11.svelte.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		tab: Tab;
		onclose: () => void;
	}
	let { tab, onclose }: Props = $props();

	const connectionId = $derived(tab.connectionId ?? '');
	const label = $derived(tab.sessionName || tab.title);
	const recentKey = $derived(`reachercm.x11.recent.${tab.sessionId ?? tab.sshConnectParams?.host ?? 'adhoc'}`);

	let status = $state<X11Status | null>(null);
	let statusRead = $state(false);
	let apps = $state<XApp[]>([]);
	let command = $state('');
	let recent = $state<string[]>([]);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let inputEl = $state<HTMLInputElement>();

	function loadRecent(): void {
		try {
			const v = JSON.parse(localStorage.getItem(recentKey) ?? '[]');
			recent = Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
		} catch {
			recent = [];
		}
	}

	async function refresh(): Promise<void> {
		apps = await sshX11Apps(connectionId).catch(() => []);
	}

	onMount(() => {
		loadRecent();
		void sshX11Status(connectionId)
			.then((s) => (status = s))
			.catch(() => (status = null))
			.finally(() => (statusRead = true));
		void refresh();
		inputEl?.focus();
		const un = listen(`ssh-x11-apps-${connectionId}`, () => void refresh());
		// Output of running programs is read now and then, for its last lines.
		const timer = setInterval(() => {
			if (apps.some((a) => a.running)) void refresh();
		}, 2000);
		return () => {
			clearInterval(timer);
			void un.then((f) => f());
		};
	});

	let usable = $derived(!!status && (status.state === 'on' || status.state === 'waiting'));

	async function run(cmd = command): Promise<void> {
		const c = cmd.trim();
		if (!c || busy) return;
		busy = true;
		error = null;
		try {
			await sshX11Run(connectionId, c);
			recent = remember(recent, c);
			localStorage.setItem(recentKey, JSON.stringify(recent));
			command = '';
			await refresh();
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}

	function forget(c: string): void {
		recent = recent.filter((x) => x !== c);
		localStorage.setItem(recentKey, JSON.stringify(recent));
	}

	async function stopApp(a: XApp): Promise<void> {
		await sshX11AppStop(connectionId, a.id);
		await refresh();
	}

	async function clearEnded(): Promise<void> {
		await sshX11AppsClear(connectionId);
		await refresh();
	}

	function onKey(e: KeyboardEvent): void {
		if (e.key === 'Enter') {
			e.preventDefault();
			void run();
		}
	}

	function since(ms: number): string {
		return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	}
</script>

<Modal open title={t('xrun.title', { host: label })} maxWidth="620px" {onclose}>
	<div class="xrun">
		{#if statusRead && !usable}
			<p class="warn">{status ? t('xrun.x11_not_working') : t('xrun.x11_off')}</p>
			{#if status}<div><Button variant="secondary" onclick={() => { onclose(); openX11(tab.id); }}>{t('xrun.open_x11')}</Button></div>{/if}
		{/if}
		<div class="row">
			<input
				bind:this={inputEl}
				bind:value={command}
				type="text"
				class="cmd-input"
				placeholder={t('xrun.placeholder')}
				aria-label={t('xrun.command')}
				autocomplete="off"
				autocapitalize="off"
				spellcheck="false"
				disabled={tab.link === 'down'}
				onkeydown={onKey}
			/>
			<Button variant="primary" disabled={busy || !command.trim() || tab.link === 'down'} onclick={() => void run()}>{busy ? t('xrun.starting') : t('xrun.run')}</Button>
		</div>
		<p class="muted small">{t('xrun.hint')}</p>
		{#if error}<p class="error" role="alert">{error}</p>{/if}

		{#if recent.length}
			<h4>{t('xrun.recent')}</h4>
			<div class="chips">
				{#each recent as r (r)}
					<span class="chip">
						<button type="button" class="chip-run mono" title={t('xrun.run_again')} disabled={busy || tab.link === 'down'} onclick={() => void run(r)}>{r}</button>
						<button type="button" class="chip-x" title={t('xrun.forget')} aria-label={t('xrun.forget')} onclick={() => forget(r)}>×</button>
					</span>
				{/each}
			</div>
		{/if}

		{#if apps.length}
			<h4>{t('xrun.started')}</h4>
			<ul class="apps">
				{#each apps as a (a.id)}
					{@const why = endReason(a)}
					<li>
						<div class="app-head">
							<span class="dot" class:on={a.running}></span>
							<span class="mono name">{a.command}</span>
							<span class="muted small">{since(a.started)}</span>
							<span class="grow"></span>
							{#if a.running}
								<Button variant="secondary" onclick={() => void stopApp(a)}>{t('xrun.stop')}</Button>
							{:else}
								<span class="muted small">{a.exitCode === null ? t('xrun.ended') : t('xrun.exited', { code: a.exitCode })}</span>
							{/if}
						</div>
						{#if why}<p class="warn small">{t(`xrun.why_${why}`)}</p>{/if}
						{#if !a.running && a.output.trim() && (why || a.exitCode !== 0)}
							<pre class="out">{a.output.trim()}</pre>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</div>
	{#snippet actions()}
		{#if apps.some((a) => !a.running)}
			<Button variant="secondary" onclick={() => void clearEnded()}>{t('xrun.clear_ended')}</Button>
		{/if}
		<Button variant="primary" onclick={onclose}>{t('common.close')}</Button>
	{/snippet}
</Modal>

<style>
	.xrun {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
	}

	.row {
		display: flex;
		gap: 8px;
		align-items: center;
	}

	.cmd-input {
		flex: 1;
		min-width: 0;
		font-family: var(--font-mono, monospace);
		font-size: 0.8125rem;
	}

	h4 {
		margin: 6px 0 0;
		font-size: 0.75rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--color-text-secondary);
	}

	.muted,
	.warn,
	.error {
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

	.small {
		font-size: 0.75rem;
	}

	.mono {
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
	}

	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.chip {
		display: inline-flex;
		align-items: center;
		max-width: 100%;
		border: 1px solid var(--color-border);
		border-radius: 999px;
		overflow: hidden;
	}

	.chip button {
		border: none;
		background: transparent;
		color: var(--color-text-primary);
		cursor: pointer;
		padding: 2px 8px;
	}

	.chip-run {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.chip-x {
		padding: 2px 6px 2px 2px;
		color: var(--color-text-secondary);
	}

	.chip button:hover:not(:disabled) {
		background: var(--color-bg-hover, color-mix(in srgb, currentColor 12%, transparent));
	}

	.apps {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.app-head {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
	}

	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.grow {
		flex: 1;
	}

	.dot {
		flex-shrink: 0;
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--color-text-secondary);
	}

	.dot.on {
		background: var(--color-success);
	}

	.out {
		margin: 2px 0 0;
		max-height: 140px;
		overflow: auto;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		font-family: var(--font-mono, monospace);
		font-size: 0.6875rem;
		white-space: pre-wrap;
		user-select: text;
	}
</style>
