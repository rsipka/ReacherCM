<script lang="ts">
	import { requestZmodem } from '#lib/state/zmodem.js';
	import { sessionAddress } from '#lib/utils/address.js';
	/**
	 * The bar over a terminal pane: what it is connected to, and the actions
	 * people reach for while working in it, one click away instead of in the
	 * tab's right-click menu. Each pane of a split has its own. "More" opens
	 * that same tab menu, so nothing here is a second copy of it.
	 */
	import type { Tab } from '#lib/state/tabs.svelte.js';
	import { splitWith, unsplit, getSplit, getTabs, getDraggedTab, setDraggedTab, canShowFilesView, toggleFilesView, tabSessionId } from '#lib/state/tabs.svelte.js';
	import { tabColorOf } from '#lib/state/tab-colors.svelte.js';
	import { SPLIT_MIN_WIDTH, contains } from '#lib/terminal/split.js';
	import { isMobile } from '#lib/platform.js';
	import { actionLabel } from '#lib/state/shortcuts.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { isBroadcastTarget, toggleBroadcastTarget } from '#lib/state/broadcast.svelte.js';
	import { openHistoryPanel, tabHistory } from '#lib/state/history.svelte.js';
	import { finderFor, freshFind, pendingFind } from '#lib/state/terminal-find.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getSettings, updateSetting } from '#lib/state/settings.svelte.js';
	import { tick } from 'svelte';
	import TmuxMenu from './TmuxMenu.svelte';
	import DbMenu, { type MenuItem } from '#lib/components/db/DbMenu.svelte';
	import { captureTab } from '#lib/state/capture.js';
	import { CAMERA_ICON } from '#lib/terminal/snapshot.js';
	import { formatHops, formatProxyAddress, ROUTE_ICON } from '#lib/utils/route.js';
	import { wireguardName, wireguardProfiles } from '#lib/state/wireguard.svelte.js';
	import { sshConnectionAlgorithms, sshX11Status, type X11Status } from '#lib/ipc/ssh.js';
	import { pqMark } from '#lib/utils/pqc.js';
	import { openPqServer } from '#lib/state/pq-server.svelte.js';
	import { openX11 } from '#lib/state/x11.svelte.js';
	import { minutesLeft, x11Tone } from '#lib/terminal/x11.js';
	import { listen } from '@tauri-apps/api/event';
	import { gutterEnabled, gutterShown, toggleGutter } from '#lib/state/terminal-gutter.svelte.js';

	interface Props {
		tab: Tab;
		/** Lets a hover-only bar stay shown while its find field is open. */
		onfindopen?: (open: boolean) => void;
	}

	let { tab, onfindopen }: Props = $props();

	const ICONS = {
		find: 'M11 4.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM20 20l-4.2-4.2',
		files: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
		dualPane: 'M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM12 4v16M6 8h3M6 11h3M15 8h3M15 11h3',
		terminal: 'M4 17l6-5-6-5M12 19h8',
		snippets: 'M8 6l-5 6 5 6M16 6l5 6-5 6M13.5 4l-3 16',
		upload: 'M12 16V4M7 9l5-5 5 5M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3',
		download: 'M12 4v12M7 11l5 5 5-5M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3',
		history: 'M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7v5l3 2',
		broadcast: 'M12 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM8 8a5.6 5.6 0 0 0 0 8M16 8a5.6 5.6 0 0 1 0 8M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14',
		split: 'M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM12 4v16',
		gutter: 'M4 5h2M4 9h2M4 13h2M4 17h2M9 3v18M12 5h8M12 9h8M12 13h8M12 17h5',
		highlight: 'M9 11l-6 6v3h9l3-3M22 12l-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4',
		more: 'M5 12h.01M12 12h.01M19 12h.01',
		shield: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z',
		up: 'M6 15l6-6 6 6',
		down: 'M6 9l6 6 6-6',
		close: 'M6 6l12 12M18 6L6 18'
	};

	let remote = $derived(tab.type === 'ssh' || tab.type === 'telnet' || tab.type === 'serial');
	let params = $derived(tab.sshConnectParams ?? tab.telnetConnectParams);
	let address = $derived(
		tab.serialConnectParams ? sessionAddress({ kind: 'serial', host: tab.serialConnectParams.port, serial: tab.serialConnectParams.options }) : params ? `${'username' in params && params.username ? params.username + '@' : ''}${params.host}:${params.port}` : ''
	);
	let protocol = $derived(
		tab.type === 'ssh' ? (tab.filesProtocol?.toUpperCase() ?? 'SSH') : tab.type === 'telnet' ? 'Telnet' : tab.type === 'serial' ? t('session.protocol_serial') : tab.wslDistro ? 'WSL' : t('termbar.local')
	);
	/** Not a direct connection: the same marks as the session list, with the
	 *  hops or the proxy in their tooltip. */
	let jumpTip = $derived(
		tab.type === 'ssh' && tab.sshConnectParams?.jumpChain?.length ? t('session.via_jump', { hops: formatHops(tab.sshConnectParams.jumpChain) }) : ''
	);
	let proxyTip = $derived(
		tab.type === 'ssh' && tab.sshConnectParams?.proxy?.host
			? t('session.via_proxy', { type: tab.sshConnectParams.proxy.proxy_type.toUpperCase(), address: formatProxyAddress(tab.sshConnectParams.proxy) })
			: ''
	);
	/** Connected through a WireGuard tunnel: it is on while this tab is. */
	let wireguardTip = $derived.by(() => {
		const id = (tab.type === 'ssh' || tab.type === 'telnet') && tab.link !== 'down' ? params?.wireguard : null;
		if (!id) return '';
		wireguardProfiles();
		return t('session.via_wireguard', { name: wireguardName(id) });
	});
	/** The key exchange this SSH connection settled on, read once it is up
	 *  (a few tries, as the first one can come before it). None on a shared
	 *  ControlMaster connection. */
	let negotiatedKex = $state<string | null>(null);
	let kexFor: string | null = null;
	$effect(() => {
		const id = tab.type === 'ssh' && !tab.link ? (tab.connectionId ?? null) : null;
		if (id === kexFor) return;
		kexFor = id;
		negotiatedKex = null;
		if (!id) return;
		let tries = 0;
		const read = (): void => {
			sshConnectionAlgorithms(id)
				.then((a) => {
					if (kexFor !== id) return;
					if (a) negotiatedKex = a.kex;
					else if (++tries < 5) setTimeout(read, 1500);
				})
				.catch(() => {});
		};
		read();
	});
	/** X11 forwarding, when the session asks for it: read once the tab is
	 *  up, again when the server answers, and every half minute (the time
	 *  left for new windows counts down). */
	let x11 = $state<X11Status | null>(null);
	$effect(() => {
		const id = tab.type === 'ssh' && !tab.link ? (tab.connectionId ?? null) : null;
		x11 = null;
		if (!id) return;
		let gone = false;
		const read = (): void => {
			sshX11Status(id)
				.then((s) => {
					if (!gone) x11 = s;
				})
				.catch(() => {});
		};
		read();
		const timer = setInterval(read, 30_000);
		const unlisten = listen(`ssh-x11-${id}`, read);
		return () => {
			gone = true;
			clearInterval(timer);
			void unlisten.then((f) => f());
		};
	});
	let x11Tip = $derived.by(() => {
		if (!x11) return '';
		const s = x11.state;
		const text =
			s === 'on'
				? x11.trusted || x11.remainingSecs === null
					? t('x11.tip_on')
					: t('x11.tip_on_left', { minutes: minutesLeft(x11.remainingSecs) })
				: t(`x11.tip_${s}`);
		return `${text}\n${t('x11.tip_click')}`;
	});

	/** Post-quantum key exchange, said plainly: a green PQ when it is in use,
	 *  and (if asked for in Settings) an amber one when it is not. */
	let pq = $derived(pqMark(negotiatedKex, getSettings().sshPqStatus));
	let pqTip = $derived.by(() => {
		if (!pq || !negotiatedKex) return '';
		const text = pq === 'pq' ? t('pqc.bar_on', { kex: negotiatedKex }) : t('pqc.bar_off', { kex: negotiatedKex });
		return [text, jumpTip ? t('pqc.bar_jump') : '', t('pqc.bar_click')].filter(Boolean).join('\n');
	});
	let tmuxName = $derived(tab.type === 'ssh' ? (tab.sshConnectParams?.tmux?.name ?? null) : null);
	let tap = $derived(tabHistory(tab.id));
	let log = $derived(tap?.log ?? null);
	let linkState = $derived(tab.link === 'down' ? 'down' : tab.link === 'reconnecting' ? 'reconnecting' : remote ? 'up' : 'local');
	let stateLabel = $derived(
		linkState === 'down' ? t('tabs.disconnected') : linkState === 'reconnecting' ? t('terminal.reconnecting') : linkState === 'up' ? t('termbar.connected') : t('termbar.local')
	);
	let broadcasting = $derived(isBroadcastTarget(tab.id));
	/** Errors and addresses in colour: the same switch as in Settings, for
	 *  every terminal, so it is one click to turn off when it gets in the way. */
	const settings = getSettings();
	let highlighting = $derived(settings.terminalHighlight);
	let highlightTip = $derived(highlighting ? t('highlight.turn_off') : t('highlight.turn_on'));
	let barColor = $derived(tabColorOf(tabSessionId(tab)));
	let split = $derived(getSplit());
	let inSplit = $derived(contains(split, tab.id));
	// A phone or tablet has no local shell to open beside a lone tab, and a
	// phone's screen is too narrow to show a split at all.
	const mobile = isMobile();
	/** Line numbers and times: shown or hidden in this tab only. */
	let gutterAvailable = $derived(gutterEnabled(settings));
	let gutterOn = $derived(gutterShown(tab.id, settings, mobile));
	let gutterTip = $derived(gutterOn ? t('terminal.gutter_hide') : t('terminal.gutter_show'));
	let innerWidth = $state(typeof window === 'undefined' ? 1200 : window.innerWidth);
	let splitShown = $derived(!mobile || innerWidth >= SPLIT_MIN_WIDTH);
	let splitBlocked = $derived(mobile && !inSplit && getTabs().length < 2);
	let splitTip = $derived(inSplit ? t('split.unsplit') : splitBlocked ? t('split.need_second') : t('split.right'));

	// ---- Find ----------------------------------------------------------------
	let findOpen = $state(false);
	let query = $state('');
	let caseSensitive = $state(false);
	let notFound = $state(false);
	let findEl = $state<HTMLInputElement>();

	async function openFind(text?: string): Promise<void> {
		findOpen = true;
		if (text) query = text;
		onfindopen?.(true);
		await tick();
		findEl?.focus();
		findEl?.select();
		if (text) find();
	}

	function closeFind(): void {
		findOpen = false;
		notFound = false;
		onfindopen?.(false);
		finderFor(tab.id)?.clear();
	}

	function find(backwards = false): void {
		const f = finderFor(tab.id);
		if (!f || !query) {
			notFound = false;
			return;
		}
		notFound = !(backwards ? f.previous(query, caseSensitive) : f.next(query, caseSensitive));
	}

	let lastRequest = 0;
	$effect(() => {
		const r = pendingFind();
		if (r && r.tabId === tab.id && r.at !== lastRequest) {
			lastRequest = r.at;
			if (freshFind(r)) void openFind(r.text);
		}
	});

	function onFindKey(e: KeyboardEvent): void {
		if (e.key === 'Enter') {
			e.preventDefault();
			find(e.shiftKey);
		} else if (e.key === 'Escape') {
			e.preventDefault();
			closeFind();
		}
	}

	// ---- Other actions -------------------------------------------------------
	function showSection(section: 'explorer' | 'snippets'): void {
		window.dispatchEvent(new CustomEvent('reach:sidebar-section', { detail: section }));
	}

	/** Drag the pane by its name to another place in the split (desktop). */
	function beginDrag(e: PointerEvent): void {
		if (e.button !== 0 || mobile) return;
		const x0 = e.clientX;
		const y0 = e.clientY;
		const move = (ev: PointerEvent) => {
			if (!getDraggedTab() && Math.hypot(ev.clientX - x0, ev.clientY - y0) > 6) setDraggedTab(tab.id);
		};
		const up = () => {
			window.removeEventListener('pointermove', move);
			window.removeEventListener('pointerup', up);
		};
		window.addEventListener('pointermove', move);
		window.addEventListener('pointerup', up);
	}

	function toggleSplit(): void {
		if (splitBlocked) addToast(t('split.need_second'), 'info');
		else if (inSplit) unsplit();
		else splitWith(tab.id, 'right');
	}

	// ---- Screenshot ----------------------------------------------------------
	let captureMenu = $state<{ x: number; y: number } | null>(null);

	function openCapture(e: MouseEvent): void {
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		captureMenu = captureMenu ? null : { x: r.left, y: r.bottom + 2 };
	}

	let captureItems = $derived.by((): MenuItem[] => {
		const name = tab.sessionName || tab.title;
		return [
			{ label: t('capture.copy'), hint: actionLabel('capture.copy'), action: () => void captureTab(tab.id, 'copy', name) },
			{ label: t('capture.save'), hint: actionLabel('capture.save'), action: () => void captureTab(tab.id, 'save', name) }
		];
	});

	/** The tab's own right-click menu, opened under the button. */
	function openMore(e: MouseEvent): void {
		const el = document.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape(tab.id)}"]`);
		if (!el) return;
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: r.right, clientY: r.bottom + 2 }));
	}
</script>

{#snippet icon(d: string, size = 15)}
	<svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
		<path {d} stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
	</svg>
{/snippet}

<svelte:window bind:innerWidth />

<div class="term-bar" class:colored={!!barColor} style:--tab-color={barColor} role="toolbar" aria-label={t('termbar.label')}>
	<span class="state {linkState}" role="img" aria-label={stateLabel} title={stateLabel}></span>
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<span class="name" class:grab={!mobile} title={mobile ? undefined : t('split.drag_hint')} onpointerdown={beginDrag}>{tab.sessionName || tab.title}</span>
	{#if address}<span class="address">{address}</span>{/if}
	{#if remote || tab.wslDistro}<span class="badge">{protocol}</span>{/if}
	{#if pq}<button type="button" class="pq {pq}" aria-label={pqTip} title={pqTip} onclick={() => openPqServer(tab.id)}>{@render icon(ICONS.shield, 12)}<span class="pq-text">{pq === 'pq' ? t('pqc.tag') : t('pqc.tag_off')}</span></button>{/if}
	{#if x11}<button type="button" class="x11 {x11Tone(x11.state)}" aria-label={x11Tip} title={x11Tip} onclick={() => openX11(tab.id)}>X11</button>{/if}
	{#if jumpTip}<span class="route" role="img" aria-label={jumpTip} title={jumpTip}>{@render icon(ROUTE_ICON.jump, 13)}</span>{/if}
	{#if proxyTip}<span class="route" role="img" aria-label={proxyTip} title={proxyTip}>{@render icon(ROUTE_ICON.proxy, 13)}</span>{/if}
	{#if wireguardTip}<span class="route wg" role="img" aria-label={wireguardTip} title={wireguardTip}>{@render icon(ROUTE_ICON.wireguard, 13)}<span class="wg-text">WG</span></span>{/if}
	{#if tmuxName}<TmuxMenu {tab} name={tmuxName} />{/if}
	{#if log}<span class="rec" class:paused={log.paused} title={log.paused ? t('history.log_paused_hint') : t('termbar.logging')}>{t('termbar.log')}</span>{/if}

	<span class="grow"></span>

	{#if findOpen}
		<div class="find" class:missing={notFound}>
			<input
				bind:this={findEl}
				bind:value={query}
				type="text"
				placeholder={t('termbar.find_placeholder')}
				aria-label={t('termbar.find')}
				onkeydown={onFindKey}
				oninput={() => find()}
			/>
			<button class="ib small" class:on={caseSensitive} type="button" onclick={() => { caseSensitive = !caseSensitive; find(); }} title={t('termbar.match_case')} aria-label={t('termbar.match_case')} aria-pressed={caseSensitive}>Aa</button>
			<button class="ib small" type="button" onclick={() => find(true)} title={t('termbar.previous')} aria-label={t('termbar.previous')}>{@render icon(ICONS.up, 14)}</button>
			<button class="ib small" type="button" onclick={() => find()} title={t('termbar.next')} aria-label={t('termbar.next')}>{@render icon(ICONS.down, 14)}</button>
			<button class="ib small" type="button" onclick={closeFind} title={t('common.close')} aria-label={t('common.close')}>{@render icon(ICONS.close, 13)}</button>
		</div>
	{:else}
		<button class="ib" type="button" onclick={() => void openFind()} title={`${t('termbar.find')} (Ctrl+Shift+F)`} aria-label={t('termbar.find')}>{@render icon(ICONS.find)}</button>
	{/if}
	{#if tab.type === 'ssh'}
		<button class="ib" type="button" onclick={() => showSection('explorer')} title={t('termbar.files')} aria-label={t('termbar.files')}>{@render icon(ICONS.files)}</button>
	{/if}
	{#if canShowFilesView(tab)}
		<button class="ib" class:on={tab.filesView} type="button" onclick={() => toggleFilesView(tab.id)} title={`${tab.filesView ? t('files.back_to_terminal') : t('files.open_full')} (${actionLabel('files.toggle')})`} aria-label={t('files.open_full')} aria-pressed={!!tab.filesView}>{@render icon(tab.filesView ? ICONS.terminal : ICONS.dualPane)}</button>
	{/if}
	{#if remote && !mobile}
		<button class="ib" type="button" onclick={() => requestZmodem(tab.id, 'files')} disabled={tab.link === 'down'} title={t('zmodem.send_files_hint')} aria-label={t('zmodem.send_files')}>{@render icon(ICONS.upload)}</button>
		<button class="ib" type="button" onclick={() => requestZmodem(tab.id, 'download-folder')} disabled={tab.link === 'down'} title={t('zmodem.download_folder_hint')} aria-label={t('zmodem.download_folder')}>{@render icon(ICONS.download)}</button>
	{/if}
	<button class="ib" type="button" onclick={() => showSection('snippets')} title={t('sidebar.snippets')} aria-label={t('sidebar.snippets')}>{@render icon(ICONS.snippets)}</button>
	{#if remote}
		<button class="ib" type="button" onclick={() => openHistoryPanel({ sessionId: tab.sessionId, sessionName: tab.sessionName, tabId: tab.id })} title={`${t('termbar.history')} (Ctrl+Shift+H)`} aria-label={t('termbar.history')}>{@render icon(ICONS.history)}</button>
	{/if}
	{#if !mobile}
		<button class="ib" class:on={!!captureMenu} type="button" onclick={openCapture} title={t('capture.button')} aria-label={t('capture.button')} aria-haspopup="menu" aria-expanded={!!captureMenu}>{@render icon(CAMERA_ICON)}</button>
	{/if}
	{#if gutterAvailable}
		<button class="ib" class:on={gutterOn} type="button" onclick={() => toggleGutter(tab.id, settings, mobile)} title={gutterTip} aria-label={gutterTip} aria-pressed={gutterOn}>{@render icon(ICONS.gutter)}</button>
	{/if}
	<button class="ib" class:on={highlighting} type="button" onclick={() => updateSetting('terminalHighlight', !highlighting)} title={highlightTip} aria-label={t('highlight.setting')} aria-pressed={highlighting}>{@render icon(ICONS.highlight)}</button>
	<span class="sep"></span>
	<button class="ib" class:on={broadcasting} type="button" onclick={() => toggleBroadcastTarget(tab.id)} title={t('broadcast.tab_toggle')} aria-label={t('broadcast.tab_toggle')} aria-pressed={broadcasting}>{@render icon(ICONS.broadcast)}</button>
	{#if splitShown}
		<button class="ib" class:on={inSplit} type="button" onclick={toggleSplit} class:blocked={splitBlocked} aria-disabled={splitBlocked} title={splitTip} aria-label={splitTip} aria-pressed={inSplit}>{@render icon(ICONS.split)}</button>
	{/if}
	<span class="sep"></span>
	<button class="ib" type="button" onclick={openMore} title={t('termbar.more')} aria-label={t('termbar.more')} aria-haspopup="menu">{@render icon(ICONS.more, 17)}</button>
</div>

{#if captureMenu}
	<DbMenu x={captureMenu.x} y={captureMenu.y} items={captureItems} onclose={() => (captureMenu = null)} />
{/if}

<style>
	/* The session's tab colour, as a band down the left edge. */
	.term-bar.colored {
		box-shadow: inset 3px 0 0 var(--tab-color);
	}

	.term-bar {
		display: flex;
		align-items: center;
		gap: 6px;
		height: 34px;
		flex: 0 0 34px;
		padding: 0 6px 0 12px;
		background: var(--color-bg-secondary);
		border-bottom: 1px solid var(--color-border);
		font-size: 0.78125rem;
		color: var(--color-text-secondary);
		min-width: 0;
		overflow: hidden;
	}

	.state {
		flex: 0 0 8px;
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--color-text-tertiary);
	}

	.state.up {
		background: var(--color-success);
		box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-success) 22%, transparent);
	}

	.state.reconnecting {
		background: var(--color-warning);
	}

	.state.down {
		background: var(--color-danger);
	}

	.name.grab {
		cursor: grab;
	}

	.name {
		font-weight: 600;
		color: var(--color-text-primary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
		flex: 0 1 auto;
	}

	.address {
		font-family: var(--font-mono);
		font-size: 0.75rem;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
		flex: 0 2 auto;
	}

	.badge {
		flex-shrink: 0;
		padding: 0 6px;
		border: 1px solid var(--color-border-strong);
		border-radius: 4px;
		font-size: var(--text-2xs);
		font-weight: 600;
		line-height: 16px;
	}

	.route {
		flex-shrink: 0;
		display: inline-flex;
		color: var(--color-text-secondary);
	}

	/* The tunnel is on while this tab is connected: said in colour. */
	.route.wg {
		align-items: center;
		gap: 2px;
		color: var(--color-success);
	}

	.wg-text {
		font-size: 0.625rem;
		font-weight: 600;
		letter-spacing: 0.02em;
	}

	/* Post-quantum key exchange in use (green) or, when asked for, not (amber). */
	.pq {
		flex-shrink: 0;
		display: inline-flex;
		align-items: center;
		gap: 2px;
		padding: 0 2px;
		border: none;
		border-radius: 4px;
		background: transparent;
		font: inherit;
		color: var(--color-success);
		cursor: pointer;
	}

	.pq:hover {
		background: var(--color-bg-hover, color-mix(in srgb, currentColor 12%, transparent));
	}

	.pq.classical {
		color: var(--color-warning);
	}

	.pq-text {
		font-size: 0.625rem;
		font-weight: 600;
		letter-spacing: 0.02em;
	}

	/* X11 forwarding: working (green), waiting (grey) or needing a look (amber). */
	.x11 {
		flex-shrink: 0;
		padding: 0 3px;
		border: none;
		border-radius: 4px;
		background: transparent;
		font: inherit;
		font-size: 0.625rem;
		font-weight: 600;
		letter-spacing: 0.02em;
		color: var(--color-success);
		cursor: pointer;
	}

	.x11:hover {
		background: var(--color-bg-hover, color-mix(in srgb, currentColor 12%, transparent));
	}

	.x11.wait {
		color: var(--color-text-secondary);
	}

	.x11.warn {
		color: var(--color-warning);
	}

	/* Writing to a log file is never silent. */
	.rec {
		flex-shrink: 0;
		display: inline-flex;
		align-items: center;
		gap: 5px;
		padding: 0 8px;
		border-radius: 10px;
		font-size: var(--text-2xs);
		font-weight: 700;
		line-height: 18px;
		color: var(--color-danger);
		background: color-mix(in srgb, var(--color-danger) 12%, transparent);
	}

	.rec.paused {
		color: var(--color-text-secondary);
		background: color-mix(in srgb, var(--color-text-secondary) 12%, transparent);
	}

	.rec::before {
		content: '';
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: currentColor;
	}

	.grow {
		flex: 1;
		min-width: 4px;
	}

	.sep {
		flex-shrink: 0;
		width: 1px;
		height: 18px;
		background: var(--color-border);
	}

	.ib {
		flex-shrink: 0;
		display: inline-grid;
		place-items: center;
		width: 28px;
		height: 26px;
		padding: 0;
		border: 1px solid transparent;
		border-radius: 6px;
		background: none;
		color: var(--color-text-secondary);
		font: inherit;
		font-size: 0.6875rem;
		font-weight: 600;
		cursor: pointer;
	}

	.ib:hover {
		background: var(--color-surface-hover);
		border-color: var(--color-border);
		color: var(--color-text-primary);
	}

	.ib.blocked,
	.ib:disabled {
		opacity: 0.45;
	}

	.ib:disabled {
		cursor: default;
	}

	.ib.on {
		background: var(--color-accent-subtle);
		color: var(--color-accent);
	}

	.ib.small {
		width: 24px;
		height: 22px;
	}

	.find {
		display: flex;
		align-items: center;
		gap: 2px;
		padding: 0 2px 0 8px;
		height: 26px;
		border: 1px solid var(--color-border-strong);
		border-radius: 6px;
		background: var(--color-bg-primary);
	}

	.find.missing {
		border-color: var(--color-danger);
	}

	.find input {
		width: 160px;
		min-width: 60px;
		border: none;
		outline: none;
		background: none;
		color: var(--color-text-primary);
		font: inherit;
	}

	/* A phone: the name and the actions; the address and badges give way. */
	@media (max-width: 640px) {
		.address,
		.badge {
			display: none;
		}

		.find input {
			width: 90px;
		}
	}

	@media (pointer: coarse) {
		.term-bar {
			height: 40px;
			flex-basis: 40px;
		}

		.ib {
			width: 34px;
			height: 34px;
		}
	}
</style>
