<!--
	The quick way back to an earlier command, as the app's command picker
	(src/lib/components/terminal/CommandPicker.svelte): commands newest first
	and each once, filtered as you type, those starting with the text first.
	Enter pastes the chosen one into the terminal (without Enter, so it can
	be edited), Ctrl+Enter pastes and runs it, Ctrl+C copies it, Tab
	switches between this session and all. On SSH tabs the server's own
	shell history follows (lib/history.svelte.ts has where commands come from).
-->
<script lang="ts">
	import { onMount, tick, untrack } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import { historyState, refreshSynced, searchCommands, type HistoryCommand, type ServerCommand } from './lib/history.svelte';
	import { prefs } from './lib/prefs.svelte';

	interface Props {
		/** The saved session the tab is for (its commands first). */
		sessionId: string | null;
		sessionName: string;
		/** The server's own history, when the tab can read it. */
		loadServer?: () => Promise<ServerCommand[]>;
		/** Paste the command into this terminal only (never a broadcast); `run` presses Enter. */
		onpick: (command: string, run: boolean) => void;
		/** Whether the terminal takes a paste as one unit (bracketed paste):
		 *  a command of several lines is only pasted then, else copied. */
		wholePaste: () => boolean;
		onclose: () => void;
	}
	let { sessionId, sessionName, loadServer, onpick, wholePaste, onclose }: Props = $props();

	interface Row {
		id: string;
		text: string;
		at: number;
		exit: number | null;
		where: string;
		count: number;
		/** From the server's own history: which shell's. */
		server?: string;
	}

	let text = $state('');
	let scope = $state<'session' | 'all'>(untrack(() => (sessionId ? 'session' : 'all')));
	let server = $state<ServerCommand[]>([]);
	/**
	 * The highlighted command, by its text (each command is listed once,
	 * whichever source it came from): history arriving in the background
	 * moves rows, never what Enter acts on. Null when nothing is chosen
	 * (it went away): Enter then does nothing until another is.
	 */
	let selectedId = $state<string | null>(null);
	/** A first row was chosen for this text and scope (or the user moved). */
	let chosen = false;
	let note = $state('');
	/** A command the clipboard would not take: shown to copy by hand. */
	let manual = $state<string | null>(null);
	let manualBox = $state<HTMLTextAreaElement>();
	let input = $state<HTMLInputElement>();
	let list = $state<HTMLDivElement>();
	const mac = /Mac|iPhone|iPad/.test(navigator.platform);
	const keys = { run: mac ? '⌘↩' : 'Ctrl+Enter', copy: mac ? '⌘C' : 'Ctrl+C' };

	onMount(() => {
		// The account's history is there when the app syncs it.
		if (prefs.historySync) void refreshSynced();
		void loadServer?.().then((found) => (server = found)).catch(() => undefined);
		void tick().then(() => input?.focus());
	});

	const appRows = $derived.by((): Row[] => {
		void historyState.version;
		return searchCommands(text, scope === 'session' ? sessionId : null).map(({ command, count }) => ({
			id: command.id,
			text: command.text,
			at: command.at,
			exit: command.exit,
			where: where(command),
			count
		}));
	});

	/** The server's commands that match and are not listed already. */
	const serverRows = $derived.by((): Row[] => {
		const have = new Set(appRows.map((r) => r.text.trim()));
		const q = text.trim().toLowerCase();
		const out: Row[] = [];
		for (let i = 0; i < server.length && out.length < 300; i++) {
			const c = server[i];
			if (have.has(c.text) || (q && !c.text.toLowerCase().includes(q))) continue;
			out.push({ id: `server-${i}`, text: c.text, at: 0, exit: null, where: '', count: 1, server: c.source });
		}
		return out;
	});

	const rows = $derived(prefixFirst([...appRows, ...serverRows], text));

	const selected = $derived(selectedId === null ? -1 : rows.findIndex((r) => r.text.trim() === selectedId));

	// New text or scope: the first row, once there is one.
	$effect(() => {
		void text;
		void scope;
		chosen = false;
		selectedId = null;
		note = '';
		manual = null;
	});
	$effect(() => {
		const first = rows[0]?.text.trim();
		if (!chosen && first !== undefined) {
			chosen = true;
			selectedId = first;
		} else if (selectedId !== null && !rows.some((r) => r.text.trim() === selectedId)) selectedId = null;
	});

	/** Commands that start with what is typed come first, as a shell completes them. */
	function prefixFirst(all: Row[], typed: string): Row[] {
		const q = typed.trim().toLowerCase();
		if (!q) return all;
		const starts = all.filter((r) => r.text.trimStart().toLowerCase().startsWith(q));
		return starts.length ? [...starts, ...all.filter((r) => !starts.includes(r))] : all;
	}

	function where(c: HistoryCommand): string {
		return c.name && c.name !== c.host ? c.name : c.host;
	}

	function pick(row: Row | undefined, run = false) {
		if (!row) return;
		const command = row.text.replace(/[\r\n]+$/, '');
		// Lines after the first would run one by one as they arrive: copy it instead.
		if (/[\r\n]/.test(command) && !wholePaste()) {
			void copy(row, true);
			return;
		}
		onpick(command, run);
	}

	async function copy(row: Row | undefined, multiline = false) {
		if (!row) return;
		let copied = false;
		try {
			await navigator.clipboard.writeText(row.text);
			copied = true;
		} catch {
			/* no clipboard here, or no permission */
		}
		if (!copied) {
			// Left to copy by hand, selected.
			note = t(multiline ? 'web.history_multiline_copy_failed' : 'web.history_copy_failed');
			manual = row.text;
			await tick();
			manualBox?.focus();
			manualBox?.select();
		} else if (multiline) {
			manual = null;
			note = t('web.history_multiline_copied');
			input?.focus();
		} else onclose();
	}

	async function move(by: number) {
		if (!rows.length) return;
		chosen = true;
		const at = selected < 0 ? (by < 0 ? rows.length - 1 : 0) : (((selected + by) % rows.length) + rows.length) % rows.length;
		selectedId = rows[at].text.trim();
		await tick();
		list?.querySelector('.row.selected')?.scrollIntoView({ block: 'nearest' });
	}

	function onkeydown(e: KeyboardEvent) {
		const mod = mac ? e.metaKey : e.ctrlKey;
		if (e.key === 'Escape') {
			e.preventDefault();
			onclose();
		} else if (e.key === 'Enter') {
			e.preventDefault();
			pick(rows[selected], mod);
		} else if (e.key === 'ArrowDown' || (e.ctrlKey && !e.shiftKey && e.code === 'KeyN') || (e.ctrlKey && e.shiftKey && e.code === 'KeyR')) {
			// The picker's own key again walks on down, as Ctrl+R does in a shell.
			e.preventDefault();
			void move(1);
		} else if (e.key === 'ArrowUp' || (e.ctrlKey && !e.shiftKey && e.code === 'KeyP')) {
			e.preventDefault();
			void move(-1);
		} else if (e.key === 'PageDown' || e.key === 'PageUp') {
			e.preventDefault();
			void move(e.key === 'PageDown' ? 10 : -10);
		} else if (e.key === 'Tab') {
			e.preventDefault();
			if (sessionId) scope = scope === 'session' ? 'all' : 'session';
		} else if (mod && !e.shiftKey && !e.altKey && e.code === 'KeyC' && input && input.selectionStart === input.selectionEnd) {
			e.preventDefault();
			void copy(rows[selected]);
		}
	}

	/** 5m, 3h, 2d: enough to tell recent from old. */
	function ago(ms: number): string {
		const s = Math.max(0, (Date.now() - ms) / 1000);
		if (s < 60) return t('history.ago_now');
		if (s < 3600) return t('history.ago_minutes', { n: String(Math.floor(s / 60)) });
		if (s < 86400) return t('history.ago_hours', { n: String(Math.floor(s / 3600)) });
		return t('history.ago_days', { n: String(Math.floor(s / 86400)) });
	}
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div class="scrim" onclick={onclose}></div>
<div class="picker" role="dialog" aria-modal="true" aria-label={t('history.picker_title')}>
	<div class="search">
		<span class="prompt" aria-hidden="true">$</span>
		<input
			bind:this={input}
			bind:value={text}
			{onkeydown}
			placeholder={t('history.picker_placeholder')}
			aria-label={t('history.picker_placeholder')}
			aria-controls="web-command-picker-list"
			aria-activedescendant={rows[selected] ? `web-command-picker-${selected}` : undefined}
			autocomplete="off"
			autocapitalize="off"
			spellcheck="false"
		/>
		{#if sessionId}
			<button
				type="button"
				class="scope"
				title={t('history.picker_scope_hint')}
				onclick={() => {
					scope = scope === 'session' ? 'all' : 'session';
					input?.focus();
				}}
			>
				{scope === 'session' ? sessionName || t('history.this_session') : t('history.all_sessions')}
			</button>
		{/if}
	</div>
	<div class="list" id="web-command-picker-list" role="listbox" bind:this={list}>
		{#each rows as row, i (row.id)}
			<!-- svelte-ignore a11y_click_events_have_key_events -->
			<div
				id="web-command-picker-{i}"
				class="row"
				class:selected={i === selected}
				role="option"
				tabindex="-1"
				aria-selected={i === selected}
				title={row.text}
				onclick={(e) => pick(row, mac ? e.metaKey : e.ctrlKey)}
				onmousemove={() => ((chosen = true), (selectedId = row.text.trim()))}
			>
				<code class="cmd">{row.text.replace(/[\r\n]+/g, ' ')}</code>
				{#if /[\r\n]/.test(row.text.replace(/[\r\n]+$/, ''))}<span class="lines" title={t('web.history_multiline')}>↵</span>{/if}
				{#if row.exit !== null && row.exit !== 0}<span class="exit" title={`exit ${row.exit}`}>✕</span>{/if}
				{#if row.count > 1}<span class="count">×{row.count}</span>{/if}
				{#if row.server}
					<span class="where server">{t('history.picker_server')} · {row.server}</span>
				{:else}
					{#if scope === 'all' || !sessionId}<span class="where">{row.where}</span>{/if}
					<span class="ago" title={new Date(row.at).toLocaleString()}>{ago(row.at)}</span>
				{/if}
			</div>
		{:else}
			{#if historyState.loading}
				<div class="empty">{t('web.history_loading')}</div>
			{:else}
				<div class="empty">
					{text.trim() ? t('history.no_results') : t('web.history_empty')}
					{#if scope === 'session' && sessionId}
						<br /><button type="button" class="link" onclick={() => (scope = 'all')}>{t('history.picker_search_all')}</button>
					{/if}
				</div>
			{/if}
		{/each}
	</div>
	<div class="foot" class:noted={!!note || !!historyState.error}>
		{#if note}
			<span>{note}</span>
			{#if manual !== null}
				<textarea
					class="manual"
					bind:this={manualBox}
					readonly
					rows={Math.min(6, manual.split('\n').length)}
					aria-label={t('history.picker_title')}
					onkeydown={(e) => e.key === 'Escape' && (e.preventDefault(), onclose())}>{manual}</textarea
				>
			{/if}
		{:else if historyState.error}
			<span class="error">{t(historyState.error)}</span>
		{:else if historyState.loading && rows.length}
			<span>{t('web.history_loading')}</span>
		{:else}
			<span>{t('history.picker_help', keys)}</span>
		{/if}
	</div>
</div>

<style>
	.scrim {
		position: fixed;
		inset: 0;
		z-index: 900;
		background: rgba(0, 0, 0, 0.25);
	}
	.picker {
		position: fixed;
		z-index: 901;
		top: min(12dvh, 96px);
		left: 50%;
		transform: translateX(-50%);
		width: min(720px, calc(100vw - 24px));
		max-height: calc(100dvh - min(12dvh, 96px) - 16px);
		display: flex;
		flex-direction: column;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		box-shadow: 0 12px 40px rgba(0, 0, 0, 0.35);
		overflow: hidden;
	}
	.search {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 10px;
		border-bottom: 1px solid var(--border);
	}
	.prompt {
		font-family: monospace;
		color: var(--accent);
	}
	.search input {
		flex: 1;
		min-width: 0;
		font-family: monospace;
		font-size: 14px;
		border: none;
		background: transparent;
		outline: none;
		padding: 4px 0;
	}
	.scope {
		font-size: 12px;
		padding: 2px 8px;
		white-space: nowrap;
		max-width: 40%;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.list {
		overflow-y: auto;
		min-height: 60px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 12px;
		cursor: pointer;
		font-size: 13px;
	}
	.row.selected {
		background: var(--bg-3);
		box-shadow: inset 2px 0 0 var(--accent);
	}
	.cmd {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: monospace;
	}
	.lines {
		color: var(--text-2);
		font-size: 11px;
	}
	.exit {
		color: var(--danger);
		font-size: 11px;
	}
	.count,
	.where,
	.ago {
		color: var(--text-2);
		font-size: 11px;
		white-space: nowrap;
	}
	.where {
		max-width: 30%;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.empty {
		padding: 16px 12px;
		color: var(--text-2);
		font-size: 13px;
		text-align: center;
	}
	.link {
		background: none;
		border: none;
		color: var(--accent);
		padding: 0;
		margin-top: 6px;
		cursor: pointer;
	}
	.foot {
		padding: 6px 12px;
		border-top: 1px solid var(--border);
		font-size: 11px;
		color: var(--text-2);
	}
	.manual {
		display: block;
		width: 100%;
		margin-top: 6px;
		font-family: monospace;
		font-size: 12px;
		resize: vertical;
	}
	.foot .error {
		color: var(--danger);
	}
	@media (max-width: 600px) {
		.picker {
			top: 8px;
		}
		/* The keys line; a note still shows. */
		.foot:not(.noted) {
			display: none;
		}
	}
</style>
