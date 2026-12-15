<!--
	The session log viewer, as the app's (src/lib/components/terminal/
	LogViewer.svelte): Screen replays the log through a read-only terminal,
	Text shows what that leaves as plain text, Codes shows every control
	code. Logs come from a tab (kept in the page) or a file on this computer.
-->
<script lang="ts">
	import { tick, untrack } from 'svelte';
	import { Terminal } from '@xterm/xterm';
	import { SearchAddon } from '@xterm/addon-search';
	import { Unicode11Addon } from '@xterm/addon-unicode11';
	import '@xterm/xterm/css/xterm.css';
	import { t } from '../../src/lib/i18n';
	import { withoutAltScreen, guessSize, rawParts, findAll, type RawPart } from '#lib/terminal/log-replay.js';
	import { sessionPalette, terminalOptions } from './lib/prefs.svelte';
	import { download, LOG_LIMIT, replayRows, type ViewedLog } from './lib/session-log';

	interface Props {
		log: ViewedLog;
		/** The session's own terminal theme, if any. */
		theme?: string | null;
		onclose: () => void;
	}
	let { log: shown, theme = null, onclose }: Props = $props();
	// Reload and Open another put a new log here.
	let log = $state<ViewedLog>(untrack(() => shown));
	let notice = $state('');

	type View = 'screen' | 'text' | 'raw';

	/** The Codes view stops drawing past this many characters. */
	const RAW_LIMIT = 3_000_000;
	const WIDTHS = [80, 100, 120, 132, 160, 200, 250];

	let view = $state<View>('screen');
	/** 0: the guess. */
	let widthChoice = $state(0);
	/** Keep what full-screen programs drew in the scrollback. */
	let keepFullScreen = $state(true);
	let query = $state('');
	let caseSensitive = $state(false);

	let bytes = $derived(log ? (keepFullScreen ? withoutAltScreen(log.bytes) : log.bytes) : new Uint8Array());
	let guessed = $derived(log ? guessSize(log.bytes) : { cols: 0, rows: 0 });
	let cols = $derived(widthChoice || Math.max(80, guessed.cols || 80));
	let rows = $derived(Math.max(24, guessed.rows || 24));

	const PHONE = matchMedia('(pointer: coarse)').matches;
	let palette = $derived(sessionPalette(theme) ?? {});
	let font = $derived(terminalOptions(PHONE).fontFamily);
	let fontSize = $derived(terminalOptions(PHONE).fontSize);

	// ── Screen view ────────────────────────────────────────────────────
	let host = $state<HTMLDivElement | undefined>();
	let wrap = $state<HTMLDivElement | undefined>();
	let term: Terminal | undefined;
	let search: SearchAddon | undefined;
	/** How many bytes the terminal has been given. */
	let written = 0;
	/** Where the slider is. */
	let pos = $state(0);
	let playing = $state(false);
	let screenMatches = $state<{ index: number; count: number }>({ index: -1, count: 0 });

	const decorations = {
		matchBackground: '#e8b73066',
		activeMatchBackground: '#ff9f0a',
		matchOverviewRuler: '#e8b730',
		activeMatchColorOverviewRuler: '#ff9f0a'
	};

	// A new terminal for each log, width and font; the replay starts at the end.
	$effect(() => {
		const el = host;
		const data = bytes;
		const c = cols;
		const r = rows;
		const f = font;
		const size = fontSize;
		if (!el || !log || view !== 'screen') return;
		const tm = new Terminal({
			cols: c,
			rows: r,
			fontFamily: f,
			fontSize: size,
			disableStdin: true,
			cursorBlink: false,
			cursorInactiveStyle: 'none',
			scrollback: replayRows(c),
			scrollOnEraseInDisplay: true,
			allowProposedApi: true,
			theme: untrack(() => ({ ...palette }))
		});
		const unicode = new Unicode11Addon();
		tm.loadAddon(unicode);
		tm.unicode.activeVersion = '11';
		const s = new SearchAddon();
		tm.loadAddon(s);
		const sub = s.onDidChangeResults((e) => (screenMatches = { index: e.resultIndex, count: e.resultCount }));
		tm.open(el);
		// Fill the pane when the log needs fewer rows than it has room for.
		const wrapH = wrap?.clientHeight ?? 0;
		const cellH = (tm.element?.querySelector('.xterm-screen') as HTMLElement | null)?.offsetHeight ?? 0;
		if (wrapH && cellH) {
			const fit = Math.floor((wrapH - 8) / (cellH / r));
			if (fit > r) tm.resize(c, fit);
		}
		term = tm;
		search = s;
		written = 0;
		queued = false;
		want = data.length;
		pos = data.length;
		pump();
		return () => {
			playing = false;
			sub.dispose();
			tm.dispose();
			if (term === tm) {
				term = undefined;
				search = undefined;
			}
		};
	});

	$effect(() => {
		const p = palette;
		if (term) term.options.theme = { ...p };
	});

	/** Where the replay is asked to be; the terminal catches up one write at a time. */
	let want = 0;
	/** A write is in xterm's queue: a reset now would not clear it. */
	let queued = false;

	/** Shows the replay up to `to` bytes: onward from where it is, or again from the start. */
	function seek(to: number): void {
		want = Math.max(0, Math.min(bytes.length, Math.round(to)));
		pos = want;
		pump();
	}

	/**
	 * Brings the terminal to `want`. Only one write is ever queued, and
	 * `written` moves when xterm has parsed it, so a rewind (reset and
	 * replay) never runs while bytes past the new position are still
	 * waiting to be drawn.
	 */
	function pump(): void {
		const tm = term;
		if (!tm || queued) return;
		if (want < written) {
			tm.reset();
			written = 0;
		}
		if (want === written) {
			followCursor();
			return;
		}
		const to = want;
		queued = true;
		tm.write(bytes.subarray(written, to), () => {
			if (term !== tm) return;
			queued = false;
			written = to;
			followCursor();
			pump();
		});
	}

	/** Keeps the cursor's row in sight when the screen is taller than the pane. */
	function followCursor(): void {
		const tm = term;
		const box = wrap;
		if (!tm || !box || box.scrollHeight <= box.clientHeight) return;
		const screen = tm.element?.querySelector('.xterm-screen') as HTMLElement | null;
		if (!screen) return;
		const rowH = screen.offsetHeight / tm.rows;
		const y = tm.buffer.active.cursorY * rowH;
		if (y < box.scrollTop || y + rowH > box.scrollTop + box.clientHeight) {
			box.scrollTop = Math.max(0, y - box.clientHeight + rowH * 3);
		}
	}

	let playTimer: ReturnType<typeof setInterval> | undefined;
	$effect(() => {
		if (!playing) return;
		if (untrack(() => want) >= bytes.length) seek(0);
		// About 20 seconds from start to end, whatever the size.
		const step = Math.max(64, Math.ceil(bytes.length / 600));
		playTimer = setInterval(() => {
			// Waits for the last step to be drawn before the next.
			if (queued) return;
			const next = Math.min(bytes.length, want + step);
			seek(next);
			if (next >= bytes.length) playing = false;
		}, 33);
		return () => clearInterval(playTimer);
	});

	// ── Text view (a terminal that is never shown) ──────────────────────
	let plain = $state('');
	let plainFor: { bytes: Uint8Array; cols: number; rows: number } | null = null;
	let plainBusy = $state(false);
	/** The replay kept fewer rows than the log has: its start is not in Text. */
	let plainCut = $state(false);

	/** The replay's screen and scrollback as text, wrapped lines joined. */
	function replayToText(data: Uint8Array, c: number, r: number): Promise<string> {
		return new Promise((resolve) => {
			const tm = new Terminal({ cols: c, rows: r, scrollback: replayRows(c), scrollOnEraseInDisplay: true, allowProposedApi: true });
			tm.write(data, () => {
				const buf = tm.buffer.normal;
				plainCut = buf.length >= replayRows(c) + r;
				const lines: string[] = [];
				for (let y = 0; y < buf.length; y++) {
					const line = buf.getLine(y);
					if (!line) continue;
					const s = line.translateToString(true);
					if (line.isWrapped && lines.length) lines[lines.length - 1] += s;
					else lines.push(s);
				}
				while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
				tm.dispose();
				resolve(lines.join('\n') + '\n');
			});
		});
	}

	async function ensurePlain(): Promise<string> {
		const want = { bytes, cols, rows };
		if (plainFor && plainFor.bytes === bytes && plainFor.cols === cols && plainFor.rows === rows) return plain;
		plainBusy = true;
		const text = await replayToText(bytes, cols, rows);
		plain = text;
		plainFor = want;
		plainBusy = false;
		return text;
	}

	$effect(() => {
		if (view === 'text' && log) {
			void bytes;
			void cols;
			void ensurePlain();
		}
	});

	// ── Codes view ───────────────────────────────────────────────────────
	let rawText = $derived(log && view === 'raw' ? new TextDecoder().decode(log.bytes.subarray(0, RAW_LIMIT)) : '');
	let raw = $derived(rawText ? rawParts(rawText) : []);
	let rawCut = $derived(!!log && log.bytes.length > RAW_LIMIT);

	// ── Search in Text and Codes ─────────────────────────────────────────
	let textSource = $derived(view === 'text' ? plain : view === 'raw' ? raw.map((p) => p.text).join('') : '');
	let textMatches = $derived(view === 'screen' ? [] : findAll(textSource, query, caseSensitive));
	let active = $state(0);
	let textBox = $state<HTMLPreElement | undefined>();

	$effect(() => {
		void textMatches;
		active = 0;
	});

	interface Seg extends RawPart {
		match: boolean;
		current: boolean;
	}

	/** The text in pieces: codes styled, matches marked. */
	let segments = $derived.by<Seg[]>(() => {
		const parts: RawPart[] = view === 'raw' ? raw : [{ text: plain, code: false }];
		const out: Seg[] = [];
		const len = query.length;
		let m = 0;
		let at = 0;
		for (const part of parts) {
			let from = 0;
			const end = at + part.text.length;
			while (from < part.text.length) {
				while (m < textMatches.length && textMatches[m] + len <= at + from) m++;
				const ms = textMatches[m];
				if (ms === undefined || ms >= end) {
					out.push({ ...part, text: part.text.slice(from), match: false, current: false });
					break;
				}
				const rel = ms - at;
				if (rel > from) {
					out.push({ ...part, text: part.text.slice(from, rel), match: false, current: false });
					from = rel;
				}
				const stop = Math.min(part.text.length, ms + len - at);
				out.push({ ...part, text: part.text.slice(from, stop), match: true, current: m === active });
				from = stop;
			}
			at = end;
		}
		return out;
	});

	async function showActive(): Promise<void> {
		await tick();
		textBox?.querySelector('mark.current')?.scrollIntoView({ block: 'center' });
	}

	// ── Search, both kinds ──────────────────────────────────────────────
	function next(back = false): void {
		if (!query) return;
		if (view === 'screen') {
			if (back) search?.findPrevious(query, { caseSensitive, decorations });
			else search?.findNext(query, { caseSensitive, decorations });
			return;
		}
		const n = textMatches.length;
		if (!n) return;
		active = (active + (back ? n - 1 : 1)) % n;
		void showActive();
	}

	$effect(() => {
		const q = query;
		void caseSensitive;
		if (view === 'screen') {
			if (q) search?.findNext(q, { caseSensitive, decorations, incremental: true });
			else {
				search?.clearDecorations();
				screenMatches = { index: -1, count: 0 };
			}
		} else if (q) void showActive();
	});

	let countLabel = $derived.by(() => {
		if (!query) return '';
		if (view === 'screen') {
			const { index, count } = screenMatches;
			return count ? `${index + 1}/${count}` : t('logviewer.no_matches');
		}
		return textMatches.length ? `${active + 1}/${textMatches.length}` : t('logviewer.no_matches');
	});

	let searchInput = $state<HTMLInputElement | undefined>();

	function onKeydown(e: KeyboardEvent): void {
		if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
			e.preventDefault();
			searchInput?.focus();
			searchInput?.select();
		} else if (e.key === 'Escape') {
			e.preventDefault();
			close();
		} else if (e.key === 'F3') {
			e.preventDefault();
			next(e.shiftKey);
		}
	}

	// ── Actions ─────────────────────────────────────────────────────────
	function textName(): string {
		const name = log?.name || 'session.log';
		return name.replace(/\.(log|txt)$/i, '') + '.txt';
	}

	/**
	 * The text to copy or save. When the replay dropped the log's start,
	 * the text says so on its first line, so a copy is never taken for the
	 * whole record; the original log file has everything.
	 */
	async function exportText(): Promise<string> {
		const text = await ensurePlain();
		return plainCut ? `[${t('web.log_export_cut', { name: log.name || 'session.log' })}]\n\n${text}` : text;
	}

	async function copyText(): Promise<void> {
		try {
			await navigator.clipboard.writeText(await exportText());
			notice = plainCut ? t('web.log_export_cut_notice') : t('logviewer.copied');
		} catch (e) {
			notice = String(e);
		}
	}

	async function saveText(): Promise<void> {
		download(textName(), await exportText());
		notice = plainCut ? t('web.log_export_cut_notice') : '';
	}

	function close(): void {
		playing = false;
		query = '';
		onclose();
	}

	function reloadViewedLog(): void {
		if (log.reload) log = { ...log, bytes: log.reload() };
	}

	let fileInput = $state<HTMLInputElement | undefined>();

	/** A log file from this computer (one the app saved, or a download from here). */
	async function openFile(e: Event): Promise<void> {
		const file = (e.currentTarget as HTMLInputElement).files?.[0];
		(e.currentTarget as HTMLInputElement).value = '';
		if (!file) return;
		notice = '';
		// Read only what the app itself would open.
		if (file.size > LOG_LIMIT) {
			notice = t('web.log_file_too_large', { size: sizeLabel(LOG_LIMIT) });
			return;
		}
		log = { name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) };
	}

	function sizeLabel(n: number): string {
		if (n < 1024) return `${n} B`;
		if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
		return `${(n / 1024 / 1024).toFixed(1)} MB`;
	}
</script>

<svelte:window onkeydown={onKeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && close()}>
	<div class="modal" role="dialog" aria-modal="true" aria-label={t('logviewer.title')}>
		<div class="viewer">
			<div class="head">
				<h2>{t('logviewer.title')}</h2>
				<button type="button" class="icon" title={t('web.close')} aria-label={t('web.close')} onclick={close}>×</button>
			</div>
			<div class="file">
				<span class="name">{log.name}</span>
				<span class="meta">{sizeLabel(log.bytes.length)}</span>
				<span class="spacer"></span>
				{#if log.reload}
					<button type="button" class="tool" onclick={reloadViewedLog}>{t('logviewer.reload')}</button>
				{/if}
				<button type="button" class="tool" onclick={() => fileInput?.click()}>{t('logviewer.open_other')}</button>
				<input bind:this={fileInput} type="file" hidden onchange={openFile} />
			</div>

			<div class="bar">
				<div class="seg" role="tablist" aria-label={t('logviewer.view')}>
					<button type="button" role="tab" aria-selected={view === 'screen'} class:on={view === 'screen'} title={t('logviewer.view_screen_hint')} onclick={() => (view = 'screen')}>{t('logviewer.view_screen')}</button>
					<button type="button" role="tab" aria-selected={view === 'text'} class:on={view === 'text'} title={t('logviewer.view_text_hint')} onclick={() => (view = 'text')}>{t('logviewer.view_text')}</button>
					<button type="button" role="tab" aria-selected={view === 'raw'} class:on={view === 'raw'} title={t('logviewer.view_raw_hint')} onclick={() => (view = 'raw')}>{t('logviewer.view_raw')}</button>
				</div>

				{#if view !== 'raw'}
					<label class="field" title={t('logviewer.width_hint')}>
						<span>{t('logviewer.width')}</span>
						<select bind:value={widthChoice}>
							<option value={0}>{t('logviewer.width_auto', { cols: String(Math.max(80, guessed.cols || 80)) })}</option>
							{#each WIDTHS as w (w)}
								<option value={w}>{w}</option>
							{/each}
						</select>
					</label>
					<label class="check" title={t('logviewer.keep_fullscreen_hint')}>
						<input type="checkbox" bind:checked={keepFullScreen} />
						<span>{t('logviewer.keep_fullscreen')}</span>
					</label>
				{/if}

				<span class="spacer"></span>

				<div class="find">
					<input
						bind:this={searchInput}
						type="search"
						spellcheck="false"
						placeholder={t('logviewer.search')}
						aria-label={t('logviewer.search')}
						bind:value={query}
						onkeydown={(e) => {
							if (e.key === 'Enter') {
								e.preventDefault();
								next(e.shiftKey);
							}
						}}
					/>
					<span class="count">{countLabel}</span>
					<button type="button" class="icon" title={t('logviewer.prev')} aria-label={t('logviewer.prev')} onclick={() => next(true)}>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10l4-4 4 4" /></svg>
					</button>
					<button type="button" class="icon" title={t('logviewer.next')} aria-label={t('logviewer.next')} onclick={() => next()}>
						<svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6l4 4 4-4" /></svg>
					</button>
					<button type="button" class="icon" class:on={caseSensitive} title={t('logviewer.case')} aria-label={t('logviewer.case')} aria-pressed={caseSensitive} onclick={() => (caseSensitive = !caseSensitive)}>Aa</button>
				</div>
			</div>

			{#if view === 'screen'}
				<div class="screen-wrap" bind:this={wrap} style:background={palette.background}>
					<div class="screen" bind:this={host}></div>
				</div>
				<div class="timeline">
					<button type="button" class="icon play" title={playing ? t('logviewer.pause') : t('logviewer.play')} aria-label={playing ? t('logviewer.pause') : t('logviewer.play')} onclick={() => (playing = !playing)}>
						{#if playing}
							<svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M5.5 3.5v9M10.5 3.5v9" /></svg>
						{:else}
							<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor"><path d="M5 3l8 5-8 5z" /></svg>
						{/if}
					</button>
					<input
						type="range"
						min="0"
						max={bytes.length}
						step="1"
						value={pos}
						aria-label={t('logviewer.replay_to')}
						title={t('logviewer.replay_hint')}
						oninput={(e) => {
							playing = false;
							seek(Number(e.currentTarget.value));
						}}
					/>
					<span class="meta">{bytes.length ? Math.round((pos / bytes.length) * 100) : 100}%</span>
				</div>
			{:else}
				<pre class="text" class:raw={view === 'raw'} bind:this={textBox} style:font-family={font} style:font-size="{Math.max(11, fontSize - 1)}px">{#if view === 'text' && plainBusy}{t('logviewer.preparing')}{:else}{#each segments as s, i (i)}{#if s.match}<mark class:current={s.current} class:code={s.code}>{s.text}</mark>{:else if s.code}<span class="code">{s.text}</span>{:else}{s.text}{/if}{/each}{/if}</pre>
				{#if view === 'text' && plainCut && !plainBusy}
					<p class="note">{t('web.log_view_cut')}</p>
				{/if}
				{#if view === 'raw' && rawCut}
					<p class="note">{t('logviewer.raw_cut', { size: sizeLabel(RAW_LIMIT) })}</p>
				{/if}
			{/if}

			<div class="foot">
				<span class="hint">{view === 'raw' ? t('logviewer.raw_explain') : t('logviewer.width_explain')}</span>
				{#if notice}<span class="meta" role="status">{notice}</span>{/if}
				<span class="spacer"></span>
				<button type="button" class="tool" onclick={() => void copyText()}>{t('logviewer.copy_text')}</button>
				<button type="button" class="tool" onclick={() => void saveText()}>{t('logviewer.save_text')}</button>
			</div>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 40;
		background: rgba(0, 0, 0, 0.45);
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 2vh 2vw;
	}
	.modal {
		width: min(1400px, 96vw);
		height: 88vh;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}
	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 8px 12px;
	}
	.head h2 {
		margin: 0;
		font-size: 15px;
	}
	@media (max-width: 640px) {
		.backdrop {
			padding: 0;
		}
		.modal {
			width: 100vw;
			height: 100dvh;
			border-radius: 0;
		}
	}

	.viewer {
		display: flex;
		flex-direction: column;
		height: 100%;
		min-height: 0;
	}

	.file,
	.bar,
	.timeline,
	.foot {
		display: flex;
		align-items: center;
		gap: var(--space-2, 8px);
		padding: 6px 12px;
		flex-wrap: wrap;
	}

	.file {
		border-bottom: 1px solid var(--border);
	}

	.name {
		font-weight: 600;
		color: var(--text);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}

	.meta,
	.count,
	.hint {
		font-size: 11px;
		color: var(--text-2);
		white-space: nowrap;
	}

	.hint {
		white-space: normal;
		flex: 1 1 260px;
	}

	.spacer {
		flex: 1;
	}

	.seg {
		display: inline-flex;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm, 4px);
		overflow: hidden;
	}

	.seg button {
		border: none;
		background: none;
		padding: 4px 10px;
		font-size: 12px;
		color: var(--text-2);
		cursor: pointer;
	}

	.seg button + button {
		border-left: 1px solid var(--border);
	}

	.seg button.on {
		background: var(--accent);
		color: #fff;
	}

	.field,
	.check {
		white-space: nowrap;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--text-2);
	}

	select,
	input[type='search'] {
		font-size: 12px;
		padding: 3px 6px;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm, 4px);
		background: var(--bg);
		color: var(--text);
	}

	.find {
		display: inline-flex;
		align-items: center;
		gap: 4px;
	}

	.find input {
		width: 200px;
	}

	.tool,
	.icon {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm, 4px);
		background: none;
		color: var(--text);
		font-size: 12px;
		padding: 3px 10px;
		cursor: pointer;
	}

	.icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		min-width: 24px;
		height: 24px;
		padding: 0 4px;
	}

	.tool:hover,
	.icon:hover {
		background: var(--bg-3);
	}

	.icon.on {
		background: var(--accent);
		color: #fff;
		border-color: var(--accent);
	}

	.screen-wrap {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 4px 12px;
		background: var(--terminal-bg, transparent);
	}

	.screen {
		display: inline-block;
	}

	.timeline input[type='range'] {
		flex: 1;
		min-width: 120px;
	}

	.text {
		flex: 1;
		min-height: 0;
		margin: 0 12px;
		padding: 8px;
		overflow: auto;
		white-space: pre;
		border: 1px solid var(--border);
		border-radius: var(--radius-sm, 4px);
		color: var(--text);
		background: var(--bg);
		user-select: text;
	}

	.text .code {
		color: var(--accent);
		opacity: 0.85;
	}

	.text mark {
		background: #e8b73066;
		color: inherit;
	}

	.text mark.current {
		background: #ff9f0a;
		color: #000;
	}

	.note {
		margin: 4px 12px 0;
		font-size: 11px;
		color: var(--text-2);
	}

	.foot {
		border-top: 1px solid var(--border);
		margin-top: 6px;
	}

	@media (max-width: 640px) {
		.find input {
			width: 130px;
		}
	}
</style>
