<script lang="ts">
	import { hasTag, uniqueTags } from '#lib/sessions/tags.js';
	import TagMarkers from '#lib/components/tags/TagMarkers.svelte';
	import { knownTags } from '#lib/state/tags.svelte.js';
	import {
		parseSearch,
		suggest,
		applySuggestion,
		buildSuggestContext,
		matchesSearch,
		type Suggestion,
		type TermWorld
	} from '#lib/sessions/search-query.js';
	import { getLayouts, openLayout } from '#lib/state/layouts.svelte.js';
	/**
	 * One box to reach anything: a session to connect, an open tab, a page,
	 * or an action. Ctrl+Shift+P (⇧⌘P on a Mac), or the search button in the
	 * title bar, which is how a phone opens it.
	 *
	 * Sessions are connected by the session list (see palette.svelte.ts), so
	 * every prompt and check a click on the session would have still applies.
	 */
	import { tick } from 'svelte';
	import { isPaletteOpen, closePalette, requestSessionAction, requestTerminalFocus } from '#lib/state/palette.svelte.js';
	import { pickLogToView } from '#lib/state/log-viewer.svelte.js';
	import { openHistoryPanel, openTabCommandPicker, commandPickerEnabled } from '#lib/state/history.svelte.js';
	import {
		getTabs,
		getActiveTab,
		getSessionTabStates,
		activateTab,
		createTab,
		closeTab,
		tabsBeside,
		requestCloseBeside,
		type CloseScope
	} from '#lib/state/tabs.svelte.js';
	import { canDuplicate, duplicateTab } from '#lib/terminal/duplicate-tab.js';
	import {
		getBroadcastTargets,
		isTerminalTab,
		toggleBroadcastTarget,
		broadcastToAll,
		stopBroadcast
	} from '#lib/state/broadcast.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { getSnippets, loadSnippets, pasteSnippet, canPasteSnippet } from '#lib/state/snippets.svelte.js';
	import { getActivePage, setActivePage } from '#lib/state/navigation.svelte.js';
	import { getEnabledDevopsTools } from '#lib/state/devops.svelte.js';
	import { openSettings, actionLabel } from '#lib/state/shortcuts.svelte.js';
	import { lock, vaultState } from '#lib/state/vault.svelte.js';
	import { sessionKind, sessionList, sessionListFolders, type Folder, type SessionConfig } from '#lib/ipc/sessions.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { isMobile } from '#lib/platform.js';
	import { parseAddress, sessionAddress } from '#lib/utils/address.js';

	interface Item {
		id: string;
		group: string;
		label: string;
		detail?: string;
		hint?: string;
		/** Text matched besides the label. */
		keywords?: string;
		/** Tags whose markers show beside the label, and their vault. */
		tags?: string[];
		vaultId?: string | null;
		/** A search suggestion: running it changes the query, the palette
		 *  stays open. */
		suggestion?: Suggestion;
		run: () => void;
	}

	let query = $state('');
	let selected = $state(0);
	let sessions = $state<SessionConfig[]>([]);
	let folders = $state<Folder[]>([]);
	/** Where the caret is in the query, for the word being typed. */
	let caret = $state(0);
	let input = $state<HTMLInputElement>();
	let list = $state<HTMLDivElement>();

	// Never over a held vault: it lists every session's name and host.
	let open = $derived(isPaletteOpen() && !vaultState.held);

	// Fresh each time it opens: sessions change, and a query left from last
	// time would hide what someone came for.
	$effect(() => {
		if (!open) return;
		query = '';
		selected = 0;
		caret = 0;
		void sessionList()
			.then((s) => (sessions = s))
			.catch(() => (sessions = []));
		void sessionListFolders()
			.then((f) => (folders = f))
			.catch(() => (folders = []));
		void loadSnippets();
		void tick().then(() => input?.focus());
	});

	/** Duplicate and close for the tab in front, those that would do something. */
	function activeTabActions(): Item[] {
		const tab = getActiveTab();
		if (!tab) return [];
		const group = t('palette.group_actions');
		const out: Item[] = [];
		if (canDuplicate(tab)) {
			out.push({
				id: 'action:tab-duplicate',
				group,
				label: t('tabs.duplicate_tab'),
				run: () => {
					setActivePage('terminal');
					duplicateTab(tab.id).catch((err) => addToast(t('tabs.duplicate_failed', { error: String(err) }), 'error'));
				}
			});
		}
		out.push({
			id: 'action:tab-close',
			group,
			label: t('tabs.close_tab'),
			hint: actionLabel('tab.close'),
			run: () => closeTab(tab.id)
		});
		const scopes: [CloseScope, string][] = [
			['others', 'tabs.close_others'],
			['left', 'tabs.close_left'],
			['right', 'tabs.close_right']
		];
		for (const [scope, key] of scopes) {
			if (tabsBeside(tab.id, scope).length === 0) continue;
			out.push({ id: `action:tab-close-${scope}`, group, label: t(key), run: () => requestCloseBeside(tab.id, scope) });
		}
		return [...out, ...broadcastActions(tab.id)];
	}

	/** Typing into several terminals at once (#lib/state/broadcast). */
	function broadcastActions(tabId: string): Item[] {
		const group = t('palette.group_actions');
		const targets = getBroadcastTargets();
		const out: Item[] = [];
		const keywords = t('broadcast.keywords');
		if (isTerminalTab(getActiveTab())) {
			out.push({
				id: 'action:broadcast-tab',
				group,
				label: targets.includes(tabId) ? t('broadcast.palette_remove') : t('broadcast.palette_add'),
				hint: actionLabel('broadcast.toggle'),
				keywords,
				run: () => toggleBroadcastTarget(tabId)
			});
		}
		if (getTabs().filter(isTerminalTab).length >= 2) {
			out.push({ id: 'action:broadcast-all', group, label: t('broadcast.all'), keywords, run: () => broadcastToAll() });
		}
		if (targets.length > 0) {
			out.push({ id: 'action:broadcast-stop', group, label: t('broadcast.stop'), keywords, run: stopBroadcast });
		}
		return out;
	}

	let items = $derived.by((): Item[] => {
		const out: Item[] = [];
		for (const s of sessions) {
			out.push({
				id: `session:${s.id}`,
				group: t('palette.group_sessions'),
				label: s.name,
				detail: sessionAddress(s),
				keywords: s.tags.join(' '),
				tags: s.tags,
				vaultId: s.vault_id ?? null,
				run: () => requestSessionAction({ kind: 'connect', sessionId: s.id })
			});
		}
		// Open every session with a tag (asks first, can broadcast to them).
		for (const tag of uniqueTags(sessions.flatMap((s) => s.tags))) {
			out.push({
				id: `tag:${tag}`,
				group: t('palette.group_actions'),
				label: t('tags.open_all_tagged', { tag }),
				keywords: `tag:${tag} ${t('tags.page')}`,
				run: () => requestSessionAction({ kind: 'open-tagged', tag })
			});
			if (sessions.some((s) => hasTag(s.tags, tag) && sessionKind(s) === 'ssh')) {
				out.push({
					id: `tag-run:${tag}`,
					group: t('palette.group_actions'),
					label: t('tags.run_on_tagged', { tag }),
					keywords: `tag:${tag} run command ${t('tags.page')}`,
					run: () => requestSessionAction({ kind: 'run-tagged', tag })
				});
				out.push({
					id: `tag-keys:${tag}`,
					group: t('palette.group_actions'),
					label: t('sshkeys.overview_on_tagged', { tag }),
					keywords: `tag:${tag} authorized keys ssh ${t('tags.page')}`,
					run: () => requestSessionAction({ kind: 'keys-tagged', tag })
				});
			}
		}
		for (const l of getLayouts()) {
			out.push({
				id: `layout:${l.id}`,
				group: t('palette.group_actions'),
				label: t('layouts.open_named', { name: l.name }),
				keywords: t('layouts.keywords'),
				run: () => {
					setActivePage('terminal');
					openLayout(l.id);
				}
			});
		}
		for (const tab of getTabs()) {
			out.push({
				id: `tab:${tab.id}`,
				group: t('palette.group_tabs'),
				// Named as the tab bar names it, with the address after, as a session.
				label: tab.sessionName || tab.title,
				detail: tab.sessionName && tab.sessionName !== tab.title ? tab.title : undefined,
				run: () => {
					setActivePage('terminal');
					activateTab(tab.id);
				}
			});
		}
		// Snippets, as Termius has them in its palette: typed into the open
		// terminal, not run — Enter there is still the person's to press.
		if (canPasteSnippet()) {
			for (const sn of getSnippets()) {
				out.push({
					id: `snippet:${sn.id}`,
					group: t('palette.group_snippets'),
					label: sn.name,
					detail: sn.command.split('\n')[0],
					keywords: [sn.description ?? '', ...sn.tags].join(' '),
					run: () => {
						setActivePage('terminal');
						if (pasteSnippet(sn.command)) requestTerminalFocus();
					}
				});
			}
		}
		const pages = [
			{ id: 'terminal' as const, label: () => t('nav.terminal') },
			...getEnabledDevopsTools().map((d) => ({ id: d.page, label: d.label }))
		];
		if (pages.length > 1) {
			for (const p of pages) {
				if (p.id === getActivePage()) continue;
				out.push({
					id: `page:${p.id}`,
					group: t('palette.group_pages'),
					label: p.label(),
					run: () => setActivePage(p.id)
				});
			}
		}
		// No local shell on a phone or tablet.
		if (!isMobile()) {
			out.push({
				id: 'action:new-tab',
				group: t('palette.group_actions'),
				label: t('terminal.new_tab'),
				hint: actionLabel('tab.new'),
				run: () => {
					setActivePage('terminal');
					createTab('local');
				}
			});
		}
		out.push(
			{
				id: 'action:new-session',
				group: t('palette.group_actions'),
				label: t('session.new_session'),
				hint: actionLabel('session.new'),
				run: () => requestSessionAction({ kind: 'new-session' })
			},
			{
				id: 'action:quick-connect',
				group: t('palette.group_actions'),
				label: t('session.quick_connect'),
				hint: actionLabel('session.quickConnect'),
				run: () => requestSessionAction({ kind: 'quick-connect' })
			},
			// The tab in front, as its own menu in the tab bar has it (#160).
			...activeTabActions(),
			...(canPasteSnippet() && commandPickerEnabled()
				? [
						{
							id: 'action:command-picker',
							group: t('palette.group_actions'),
							label: t('history.picker_menu'),
							hint: actionLabel('terminal.commandPicker'),
							keywords: 'history commands paste ctrl+r',
							run: () => openTabCommandPicker(getActiveTab())
						}
					]
				: []),
			{
				id: 'action:history',
				group: t('palette.group_actions'),
				label: t('history.search_menu'),
				hint: actionLabel('terminal.history'),
				run: () => {
					const tab = getActiveTab();
					openHistoryPanel({ sessionId: tab?.sessionId, sessionName: tab?.sessionName, tabId: tab?.id });
				}
			},
			{
				id: 'action:log-viewer',
				group: t('palette.group_actions'),
				label: t('logviewer.open_file'),
				keywords: 'log viewer session logging file replay',
				run: () => void pickLogToView()
			},
			{
				id: 'action:settings',
				group: t('palette.group_actions'),
				label: t('titlebar.open_settings'),
				hint: actionLabel('app.settings'),
				run: () => openSettings()
			},
			{
				id: 'action:lock',
				group: t('palette.group_actions'),
				label: t('palette.lock_vault'),
				run: () => void lock()
			}
		);
		return out;
	});

	/** How well `text` matches: a word start beats the middle, the middle
	 *  beats letters in order (`wb1` finds web-1). -1 is no match. */
	function score(text: string, q: string): number {
		const s = text.toLowerCase();
		const at = s.indexOf(q);
		if (at === 0) return 300;
		if (at > 0) return /[\s\-_.@/]/.test(s[at - 1]) ? 250 : 200 - Math.min(at, 100);
		let i = 0;
		for (const ch of s) if (ch === q[i]) i++;
		return i === q.length ? 50 : -1;
	}

	// ---- Filters: tag:, type:, folder:, is: (and -key: for "not") ------------
	// As in the Sessions search: the terms narrow the sessions, the rest of
	// the query is matched as before, and the word being typed gets
	// suggestions (values on top, keys at the end).

	let world = $derived.by((): TermWorld => ({
		folders: new Map(folders.map((f) => [f.id, f])),
		tabs: getSessionTabStates()
	}));
	let parsed = $derived(parseSearch(query));

	let suggestions = $derived.by(() => {
		if (!open || /^\s*\//.test(query)) return null;
		const ctx = buildSuggestContext(sessions, world, knownTags(), folders.map((f) => f.name), {
			favorite: t('session.search_is_favorite'),
			open: t('session.search_is_open'),
			connected: t('session.search_is_connected')
		});
		return suggest(query, caret, ctx, parsed.terms);
	});

	function suggestionItems(): { values: Item[]; keys: Item[] } {
		const values: Item[] = [];
		const keys: Item[] = [];
		if (!suggestions) return { values, keys };
		const group = t('palette.group_filters');
		for (const sg of suggestions.items) {
			const item: Item = {
				id: `suggest:${sg.insert}`,
				group,
				label: sg.kind === 'key' ? sg.insert : `${sg.neg ? t('session.search_not') + ' ' : ''}${sg.label ?? sg.value}`,
				detail: sg.kind === 'key' ? t(`session.search_key_${sg.key}${sg.neg ? '_not' : ''}`) : sg.count ? String(sg.count) : undefined,
				tags: sg.kind === 'value' && sg.key === 'tag' ? [sg.value] : undefined,
				suggestion: sg,
				run: () => takeSuggestion(sg)
			};
			(sg.kind === 'key' ? keys : values).push(item);
		}
		return { values, keys };
	}

	function takeSuggestion(sg: Suggestion): void {
		if (!suggestions) return;
		const next = applySuggestion(query, suggestions.token, sg);
		query = next.query;
		caret = next.caret;
		const el = input;
		if (el) {
			el.focus();
			queueMicrotask(() => el.setSelectionRange(next.caret, next.caret));
		}
	}

	function syncCaret(): void {
		caret = input?.selectionStart ?? query.length;
	}

	/** How well an item matches every word of the query: each word must
	 *  match its label, detail or keywords. -1 is no match. */
	function scoreItem(i: Item, words: string[]): number {
		let total = 0;
		for (const w of words) {
			const s = Math.max(score(i.label, w), i.detail ? score(i.detail, w) - 20 : -1, i.keywords ? score(i.keywords, w) - 30 : -1);
			if (s < 0) return -1;
			total += s;
		}
		return total;
	}

	/** "Connect to user@host" when the query reads as an address. */
	let addressItem = $derived.by((): Item | null => {
		if (parsed.terms.length) return null;
		const a = parseAddress(query);
		if (!a) return null;
		const text = `${a.username ? a.username + '@' : ''}${a.host}${a.port ? ':' + a.port : ''}`;
		return {
			id: 'action:connect-address',
			group: t('palette.group_actions'),
			label: t('session.connect_to_address', { address: text }),
			run: () => requestSessionAction({ kind: 'quick-connect', prefill: a })
		};
	});

	/**
	 * Open all, Run a command and Show in the list for every session the
	 * search found (not only the 50 listed), once it found two or more.
	 */
	function matchingActions(ranked: Item[]): Item[] {
		const byId = new Map(sessions.map((s) => [`session:${s.id}`, s]));
		const found = ranked.map((i) => byId.get(i.id)).filter((s): s is SessionConfig => !!s);
		if (found.length < 2) return [];
		const q = query.trim();
		const sessionIds = found.map((s) => s.id);
		const group = t('palette.group_matching');
		const out: Item[] = [
			{
				id: 'matching:open',
				group,
				label: t('palette.open_matching', { count: String(found.length) }),
				run: () => requestSessionAction({ kind: 'open-matching', sessionIds, query: q })
			}
		];
		const ssh = found.filter((s) => sessionKind(s) === 'ssh').length;
		if (ssh > 0) {
			out.push({
				id: 'matching:run',
				group,
				label: t('palette.run_matching', { count: String(ssh) }),
				run: () => requestSessionAction({ kind: 'run-matching', sessionIds, query: q })
			});
			out.push({
				id: 'matching:keys',
				group,
				label: t('palette.keys_matching', { count: String(ssh) }),
				run: () => requestSessionAction({ kind: 'keys-matching', sessionIds, query: q })
			});
		}
		out.push({
			id: 'matching:show',
			group,
			label: t('palette.show_matching'),
			run: () => requestSessionAction({ kind: 'search', query: q })
		});
		return out;
	}

	let results = $derived.by((): Item[] => {
		const q = query.trim().toLowerCase();
		if (!q) {
			// Without a query, what people reach for most: tabs, actions,
			// pages, and a first few sessions and snippets.
			const tabsEtc = items.filter((i) => !i.id.startsWith('session:') && !i.id.startsWith('snippet:'));
			return [
				...tabsEtc.filter((i) => i.id.startsWith('tab:')),
				...items.filter((i) => i.id.startsWith('session:')).slice(0, 6),
				...items.filter((i) => i.id.startsWith('snippet:')).slice(0, 4),
				...tabsEtc.filter((i) => !i.id.startsWith('tab:'))
			];
		}
		const { values, keys } = suggestionItems();
		let pool = items;
		let text = q;
		// Just one tag:x: its own Open all / Run actions say it best.
		const oneTag = parsed.terms.length === 1 && parsed.terms[0].key === 'tag' && !parsed.terms[0].neg && !parsed.text;
		if (parsed.terms.length) {
			// Only the sessions that pass the terms (and with one tag:, that
			// tag's actions).
			const byId = new Map(sessions.map((s) => [`session:${s.id}`, s]));
			pool = items.filter((i) => {
				const s = byId.get(i.id);
				if (s) return matchesSearch(s, parsed, world);
				const m = /^tag(?:-run|-keys)?:(.*)$/.exec(i.id);
				return oneTag && !!m && m[1].toLowerCase() === parsed.terms[0].value.toLowerCase();
			});
			text = parsed.text.toLowerCase();
		}
		const words = text.split(/\s+/).filter(Boolean);
		const ranked = words.length
			? pool
					.map((i) => ({ i, s: scoreItem(i, words) }))
					.filter((r) => r.s >= 0)
					.sort((a, b) => b.s - a.s)
					.map((r) => r.i)
			: pool;
		const found = ranked.slice(0, 50);
		const out = [...values, ...found];
		if (!oneTag) out.splice(values.length + found.filter((i) => i.id.startsWith('session:')).length, 0, ...matchingActions(ranked));
		if (addressItem) {
			// After a saved session that matched, as the Sessions search has it.
			if (found.some((i) => i.id.startsWith('session:'))) out.push(addressItem);
			else out.unshift(addressItem);
		}
		return [...out, ...keys];
	});

	$effect(() => {
		// A new query starts at the top.
		void results;
		selected = 0;
	});

	function run(item: Item | undefined): void {
		if (!item) return;
		if (item.suggestion) {
			item.run();
			return;
		}
		closePalette();
		item.run();
	}

	async function onkeydown(e: KeyboardEvent): Promise<void> {
		if (e.key === 'Escape') {
			e.preventDefault();
			closePalette();
		} else if (e.key === 'Tab' && !e.shiftKey && suggestions?.items.length) {
			// Tab takes the suggestion picked, or the first one.
			e.preventDefault();
			const picked = results[selected]?.suggestion;
			takeSuggestion(picked ?? suggestions.items[0]);
		} else if (e.key === 'ArrowDown' || (e.key === 'Tab' && !e.shiftKey)) {
			e.preventDefault();
			selected = (selected + 1) % Math.max(results.length, 1);
			await keepInView();
		} else if (e.key === 'ArrowUp' || (e.key === 'Tab' && e.shiftKey)) {
			e.preventDefault();
			selected = (selected - 1 + results.length) % Math.max(results.length, 1);
			await keepInView();
		} else if (e.key === 'Enter') {
			e.preventDefault();
			run(results[selected]);
		}
	}

	async function keepInView(): Promise<void> {
		await tick();
		list?.querySelector('.row.selected')?.scrollIntoView({ block: 'nearest' });
	}
</script>

{#if open}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<div class="scrim" onclick={closePalette}></div>
	<div class="palette" role="dialog" aria-modal="true" aria-label={t('palette.title')}>
		<div class="search">
			<svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
				<circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="1.8" />
				<path d="M20 20l-3.5-3.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
			</svg>
			<input
				bind:this={input}
				bind:value={query}
				{onkeydown}
				oninput={syncCaret}
				onclick={syncCaret}
				onkeyup={(e) => {
					if (e.key === 'ArrowLeft' || e.key === 'ArrowRight' || e.key === 'Home' || e.key === 'End') syncCaret();
				}}
				placeholder={t('palette.placeholder')}
				aria-label={t('palette.placeholder')}
				aria-controls="palette-list"
				aria-activedescendant={results[selected] ? `palette-${selected}` : undefined}
				autocomplete="off"
				spellcheck="false"
			/>
			<kbd class="esc">Esc</kbd>
		</div>
		<div class="list" id="palette-list" role="listbox" bind:this={list}>
			{#each results as item, i (item.id)}
				{#if i === 0 || results[i - 1].group !== item.group}
					<div class="group">{item.group}</div>
				{/if}
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				<div
					id="palette-{i}"
					class="row"
					class:selected={i === selected}
					role="option"
					tabindex="-1"
					aria-selected={i === selected}
					onpointerdown={(e) => {
						// A suggestion keeps the focus (and a phone's keyboard) in the field.
						if (item.suggestion) e.preventDefault();
					}}
					onclick={() => run(item)}
					onmousemove={() => (selected = i)}
				>
					{#if item.suggestion?.kind === 'key'}
						<code class="label key">{item.label}</code>
					{:else}
						<span class="label">{item.label}</span>
					{/if}
					{#if item.tags?.length}<TagMarkers tags={item.tags} vaultId={item.vaultId ?? null} />{/if}
					{#if item.detail}<span class="detail">{item.detail}</span>{/if}
					{#if item.hint}<kbd>{item.hint}</kbd>{/if}
				</div>
			{:else}
				<div class="empty">{t('palette.empty')}</div>
			{/each}
		</div>
		<div class="foot">{t('palette.help')} · {t('palette.help_filters')}</div>
	</div>
{/if}

<style>
	.scrim {
		position: fixed;
		inset: 0;
		z-index: 900;
		background: rgba(0, 0, 0, 0.35);
	}

	/* Near the top, where the eye already is, clear of a phone's status bar
	   and camera like the rest of the app. */
	.palette {
		position: fixed;
		z-index: 901;
		top: calc(var(--safe-top) + min(12dvh, 96px));
		left: 50%;
		transform: translateX(-50%);
		width: min(600px, calc(100vw - var(--safe-left) - var(--safe-right) - 24px));
		max-height: calc(100dvh - var(--safe-top) - var(--safe-bottom) - min(12dvh, 96px) - 16px);
		display: flex;
		flex-direction: column;
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border);
		border-radius: var(--radius-card);
		box-shadow: var(--shadow-elevated);
		overflow: hidden;
		animation: drop var(--duration-default) var(--ease-default);
	}

	@keyframes drop {
		from {
			opacity: 0;
			transform: translate(-50%, -6px);
		}
	}

	.search {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		padding: var(--space-3) var(--space-4);
		border-bottom: 1px solid var(--color-border);
		color: var(--color-text-secondary);
	}

	.search input {
		flex: 1;
		min-width: 0;
		border: none;
		outline: none;
		background: transparent;
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: var(--text-md);
		text-overflow: ellipsis;
	}

	.search input::placeholder {
		color: var(--color-text-tertiary);
	}

	.list {
		overflow-y: auto;
		padding: var(--space-1);
		max-height: 420px;
	}

	.group {
		padding: var(--space-2) var(--space-3) var(--space-1);
		font-size: var(--text-2xs);
		font-weight: 600;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--color-text-tertiary);
	}

	.row {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-height: 36px;
		padding: 0 var(--space-3);
		border-radius: var(--radius-btn);
		color: var(--color-text-primary);
		font-size: var(--text-sm);
		cursor: pointer;
	}

	.row.selected {
		background: var(--color-surface-hover);
	}

	.label {
		flex-shrink: 0;
		max-width: 60%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.label.key {
		font-family: var(--font-mono);
		font-size: var(--text-xs);
	}

	.detail {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--color-text-secondary);
		font-family: var(--font-mono);
		font-size: var(--text-xs);
	}

	kbd {
		margin-left: auto;
		flex-shrink: 0;
		padding: 1px 6px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-sm);
		font-family: var(--font-mono);
		font-size: var(--text-2xs);
		color: var(--color-text-tertiary);
	}

	.empty {
		padding: var(--space-5) var(--space-4);
		text-align: center;
		color: var(--color-text-secondary);
		font-size: var(--text-sm);
	}

	.foot {
		padding: var(--space-2) var(--space-4);
		border-top: 1px solid var(--color-border);
		font-size: var(--text-2xs);
		color: var(--color-text-tertiary);
	}

	@media (prefers-reduced-motion: reduce) {
		.palette {
			animation: none;
		}
	}

	/* A phone has no keyboard hints to give. */
	@media (pointer: coarse) {
		.foot,
		.esc {
			display: none;
		}

		.row {
			min-height: 44px;
		}
	}
</style>
