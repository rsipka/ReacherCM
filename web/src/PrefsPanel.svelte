<!--
	The synced preferences a browser can use. They are the account's, so a
	change here reaches every device that syncs preferences; the rest are
	on the Sync portal's Preferences page.
-->
<script lang="ts">
	import { DEFAULT_WORD_SEPARATORS } from '#lib/terminal/mouse.js';
	import { t } from '../../src/lib/i18n';
	import { LANGUAGES } from '../../src/lib/i18n/languages';
	import { PrefsError, prefs, savePrefs, type CursorStyle, type LogMode, type Theme } from './lib/prefs.svelte';
	import TermThemeSelect from './TermThemeSelect.svelte';

	interface Props {
		onclose: () => void;
		/** Open the tag looks (kept in the vault, as the app's Settings > Tags). */
		ontags?: () => void;
	}
	let { onclose, ontags }: Props = $props();

	let locale = $state(prefs.locale ?? '');
	let compactLayout = $state(prefs.compactLayout);
	let theme = $state<Theme>(prefs.theme);
	let fontFamily = $state(prefs.fontFamily === 'monospace' ? '' : prefs.fontFamily);
	let fontSize = $state(String(prefs.fontSize));
	let cursorStyle = $state<CursorStyle>(prefs.cursorStyle);
	let cursorBlink = $state(prefs.cursorBlink);
	let scrollback = $state(String(prefs.scrollback));
	let terminalTheme = $state(prefs.terminalThemeId);
	let lineNumbers = $state(prefs.lineNumbers);
	let timestamps = $state(prefs.timestamps);
	let gutterPhones = $state(prefs.gutterPhones);
	let logMode = $state<LogMode>(prefs.logMode);
	let rdpGfx = $state(prefs.rdpGraphicsPipeline);
	let rdpNewFormats = $state(prefs.rdpNewGraphicsFormats);
	let autoLock = $state(String(prefs.autoLockMinutes));
	let lockWhenHidden = $state(prefs.lockWhenHidden);
	let doubleClick = $state(prefs.doubleClickToOpen);
	let closeTabOnExit = $state(prefs.closeTabOnExit);
	let serverMonitoring = $state(prefs.serverMonitoring);
	let unlockKeys = $state(prefs.unlockKeysAtStart);
	let rightClick = $state(prefs.rightClick);
	let copyOnSelect = $state(prefs.copyOnSelect);
	let middleClick = $state(prefs.middleClickPaste);
	let wordSeparators = $state(prefs.wordSeparators);
	// The app's choices, and any other time set elsewhere.
	const LOCK_MINUTES = [...new Set([0, 1, 5, 15, 30, 60, prefs.autoLockMinutes])].sort((a, b) => a - b);
	let busy = $state(false);
	let error = $state('');

	const SCROLLBACK = [1000, 10000, 50000, 100000, 0];

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		const size = Number(fontSize);
		if (!Number.isInteger(size) || size < 8 || size > 32) {
			error = t('web.prefs_font_size_range');
			return;
		}
		const changes: Parameters<typeof savePrefs>[0] = {};
		if ((locale || null) !== prefs.locale && locale) changes.locale = locale;
		if (compactLayout !== prefs.compactLayout) changes.compactLayout = compactLayout;
		if (theme !== prefs.theme) changes.theme = theme;
		const family = fontFamily.trim() || 'monospace';
		if (family !== prefs.fontFamily) changes.fontFamily = family;
		if (size !== prefs.fontSize) changes.fontSize = size;
		if (cursorStyle !== prefs.cursorStyle) changes.cursorStyle = cursorStyle;
		if (cursorBlink !== prefs.cursorBlink) changes.cursorBlink = cursorBlink;
		if (Number(scrollback) !== prefs.scrollback) changes.scrollback = Number(scrollback);
		if (terminalTheme !== prefs.terminalThemeId) changes.terminalThemeId = terminalTheme;
		if (lineNumbers !== prefs.lineNumbers) changes.lineNumbers = lineNumbers;
		if (timestamps !== prefs.timestamps) changes.timestamps = timestamps;
		if (gutterPhones !== prefs.gutterPhones) changes.gutterPhones = gutterPhones;
		if (logMode !== prefs.logMode) changes.logMode = logMode;
		if (rdpGfx !== prefs.rdpGraphicsPipeline) changes.rdpGraphicsPipeline = rdpGfx;
		if (rdpNewFormats !== prefs.rdpNewGraphicsFormats) changes.rdpNewGraphicsFormats = rdpNewFormats;
		if (Number(autoLock) !== prefs.autoLockMinutes) changes.autoLockMinutes = Number(autoLock);
		if (lockWhenHidden !== prefs.lockWhenHidden) changes.lockWhenHidden = lockWhenHidden;
		if (doubleClick !== prefs.doubleClickToOpen) changes.doubleClickToOpen = doubleClick;
		if (closeTabOnExit !== prefs.closeTabOnExit) changes.closeTabOnExit = closeTabOnExit;
		if (serverMonitoring !== prefs.serverMonitoring) changes.serverMonitoring = serverMonitoring;
		if (unlockKeys !== prefs.unlockKeysAtStart) changes.unlockKeysAtStart = unlockKeys;
		if (rightClick !== prefs.rightClick) changes.rightClick = rightClick;
		if (copyOnSelect !== prefs.copyOnSelect) changes.copyOnSelect = copyOnSelect;
		if (middleClick !== prefs.middleClickPaste) changes.middleClickPaste = middleClick;
		if (wordSeparators !== prefs.wordSeparators) changes.wordSeparators = wordSeparators;
		if (Object.keys(changes).length === 0) {
			onclose();
			return;
		}
		busy = true;
		try {
			await savePrefs(changes);
			onclose();
		} catch (e) {
			error = t(e instanceof PrefsError ? e.message : 'web.prefs_failed');
		} finally {
			busy = false;
		}
	}
</script>

<form class="editor card" onsubmit={save}>
	<h2>{t('web.prefs_title')}</h2>
	<p class="muted">{t('web.prefs_body')}</p>
	<div class="grid">
		<label>
			<span>{t('web.prefs_language')}</span>
			<select bind:value={locale}>
				{#if !locale}<option value="">{t('web.prefs_language_browser')}</option>{/if}
				{#each LANGUAGES as l (l.code)}<option value={l.code}>{l.name}</option>{/each}
			</select>
		</label>
		<label>
			<span>{t('web.prefs_theme')}</span>
			<select bind:value={theme}>
				<option value="system">{t('web.prefs_theme_system')}</option>
				<option value="dark">{t('web.prefs_theme_dark')}</option>
				<option value="light">{t('web.prefs_theme_light')}</option>
			</select>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={compactLayout} aria-describedby="compact-description" />
			<span>{t('settings.compact_layout')}</span>
		</label>
		<small id="compact-description" class="hint wide">{t('settings.compact_layout_desc')}</small>
		<label>
			<span>{t('web.prefs_font')}</span>
			<input bind:value={fontFamily} placeholder="monospace" spellcheck="false" />
		</label>
		<label>
			<span>{t('web.prefs_font_size')}</span>
			<input bind:value={fontSize} inputmode="numeric" />
		</label>
		<label>
			<span>{t('web.prefs_cursor')}</span>
			<select bind:value={cursorStyle}>
				<option value="block">{t('web.prefs_cursor_block')}</option>
				<option value="underline">{t('web.prefs_cursor_underline')}</option>
				<option value="bar">{t('web.prefs_cursor_bar')}</option>
			</select>
		</label>
		<label>
			<span>{t('web.prefs_scrollback')}</span>
			<select bind:value={scrollback}>
				{#each [...new Set([...SCROLLBACK, Number(scrollback)])] as n (n)}
					<option value={String(n)}>{n === 0 ? t('web.prefs_scrollback_unlimited') : n.toLocaleString()}</option>
				{/each}
			</select>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={cursorBlink} />
			<span>{t('web.prefs_cursor_blink')}</span>
		</label>
		<label class="wide">
			<span>{t('termtheme.title')}</span>
			<TermThemeSelect bind:value={terminalTheme} />
		</label>
		<label class="check">
			<input type="checkbox" bind:checked={lineNumbers} />
			<span>{t('settings.line_numbers')}</span>
		</label>
		<label class="check">
			<input type="checkbox" bind:checked={timestamps} />
			<span>{t('settings.timestamps')}</span>
		</label>
		{#if lineNumbers || timestamps}
			<label class="check wide">
				<input type="checkbox" bind:checked={gutterPhones} />
				<span>{t('settings.gutter_phones')}</span>
			</label>
		{/if}
		<label class="wide">
			<span>{t('settings.log_mode')}</span>
			<select bind:value={logMode}>
				<option value="off">{t('settings.log_off')}</option>
				<option value="printable">{t('settings.log_printable')}</option>
				<option value="all">{t('settings.log_all')}</option>
			</select>
			<small class="hint">{t('web.prefs_log_hint')}</small>
		</label>
		<h3 class="wide">{t('web.prefs_mouse')}</h3>
		<label class="wide">
			<span>{t('settings.term_right_click')}</span>
			<select bind:value={rightClick}>
				<option value="menu">{t('settings.term_right_click_menu')}</option>
				<option value="paste">{t('settings.term_right_click_paste')}</option>
				<option value="copy-paste">{t('settings.term_right_click_copy_paste')}</option>
			</select>
			<small class="hint">{t('settings.term_right_click_desc')}</small>
		</label>
		<label class="check wide" title={t('settings.term_copy_on_select_desc')}>
			<input type="checkbox" bind:checked={copyOnSelect} />
			<span>{t('settings.term_copy_on_select')}</span>
		</label>
		<label class="check wide" title={t('settings.term_middle_click_desc')}>
			<input type="checkbox" bind:checked={middleClick} />
			<span>{t('settings.term_middle_click')}</span>
		</label>
		<label class="wide">
			<span>{t('settings.term_word_separators')}</span>
			<span class="sep-row">
				<input bind:value={wordSeparators} spellcheck="false" autocomplete="off" />
				<button type="button" onclick={() => (wordSeparators = DEFAULT_WORD_SEPARATORS)} disabled={wordSeparators === DEFAULT_WORD_SEPARATORS}>{t('settings.term_word_separators_reset')}</button>
			</span>
			<small class="hint">{t('settings.term_word_separators_desc')}</small>
		</label>
		<h3 class="wide">{t('web.prefs_sessions')}</h3>
		<label class="check wide">
			<input type="checkbox" bind:checked={doubleClick} />
			<span>{t('settings.double_click_open')}</span>
		</label>
		<small class="hint wide">{t('settings.double_click_open_desc')}</small>
		<label class="check wide">
			<input type="checkbox" bind:checked={closeTabOnExit} />
			<span>{t('settings.close_tab_on_exit')}</span>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={serverMonitoring} />
			<span>{t('settings.server_monitoring')}</span>
		</label>
		<h3 class="wide">{t('settings.rdp_section')}</h3>
		<label class="check wide" title={t('settings.rdp_gfx_desc')}>
			<input type="checkbox" bind:checked={rdpGfx} />
			<span>{t('settings.rdp_gfx')}</span>
		</label>
		<label class="check wide" title={t('settings.rdp_gfx_new_desc')}>
			<input type="checkbox" bind:checked={rdpNewFormats} disabled={!rdpGfx} />
			<span>{t('settings.rdp_gfx_new')}</span>
		</label>
		<h3 class="wide">{t('web.prefs_security')}</h3>
		<label class="wide">
			<span>{t('security.auto_lock')}</span>
			<select bind:value={autoLock}>
				{#each LOCK_MINUTES as m (m)}
					<option value={String(m)}>{m === 0 ? t('security.auto_lock_never') : t('security.auto_lock_minutes', { count: m })}</option>
				{/each}
			</select>
			<small class="hint">{t('web.prefs_auto_lock_hint')}</small>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={lockWhenHidden} />
			<span>{t('security.lock_when_hidden')}</span>
		</label>
		<small class="hint wide">{t('security.lock_when_hidden_desc')}</small>
		<label class="check wide">
			<input type="checkbox" bind:checked={unlockKeys} />
			<span>{t('security.unlock_keys_at_start')}</span>
		</label>
		<small class="hint wide">{t('web.prefs_unlock_keys_hint')}</small>
	</div>
	{#if ontags}
		<p class="small"><button type="button" class="link" onclick={ontags}>{t('web.vault_tags')}…</button></p>
	{/if}
	<p class="muted small">
		{t('web.prefs_more')}
		<a href="../account/preferences" target="_blank" rel="noopener">{t('web.prefs_portal')}</a>
	</p>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="row">
		<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
		<button type="button" onclick={onclose} disabled={busy}>{t('web.cancel')}</button>
	</div>
</form>

<style>
	.link {
		background: none;
		border: none;
		padding: 0;
		color: var(--accent, inherit);
		text-decoration: underline;
		cursor: pointer;
	}
	.editor {
		align-items: stretch;
	}
	.grid {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 10px 14px;
	}
	.wide {
		grid-column: 1 / -1;
	}
	h3 {
		margin: 6px 0 0;
		font-size: 13px;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	label.check {
		flex-direction: row;
		align-items: center;
		gap: 8px;
		color: inherit;
		font-size: 13px;
	}
	input:not([type='checkbox']),
	select {
		width: 100%;
		font-size: 13px;
	}
	input[type='checkbox'] {
		width: auto;
	}
	h2,
	p {
		margin: 0;
	}
	.small {
		font-size: 12px;
	}
	.hint {
		font-size: 11px;
		color: var(--text-2);
	}
	a {
		color: var(--accent);
	}
	.row {
		display: flex;
		gap: 8px;
	}
	@media (max-width: 560px) {
		.grid {
			grid-template-columns: 1fr;
		}
	}
	.sep-row {
		display: flex;
		gap: 8px;
	}
	.sep-row input {
		flex: 1;
		font-family: ui-monospace, Menlo, Consolas, monospace;
	}
</style>
