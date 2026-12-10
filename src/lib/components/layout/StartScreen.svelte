<script lang="ts">
	/**
	 * What the terminal page shows with no tab open: a way to connect right
	 * here (an address, a favorite, a session used lately, a local shell),
	 * not a single button and a sentence in the middle of the window.
	 */
	import { createTab } from '#lib/state/tabs.svelte.js';
	import { sessionAddress } from '#lib/utils/address.js';
	import { requestSessionAction, openPalette } from '#lib/state/palette.svelte.js';
	import { recentSessionIds } from '#lib/state/recents.svelte.js';
	import { actionLabel } from '#lib/state/shortcuts.svelte.js';
	import { sessionList, sessionSetFavorite, type SessionConfig } from '#lib/ipc/sessions.js';
	import { getSettings } from '#lib/state/settings.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { parseAddress } from '#lib/utils/address.js';
	import { isMobile } from '#lib/platform.js';
	import { t } from '#lib/state/i18n.svelte.js';

	let address = $state('');
	let sessions = $state<SessionConfig[]>([]);

	let typed = $derived(parseAddress(address));

	const settings = getSettings();

	function load(): void {
		void sessionList()
			.then((s) => (sessions = s))
			.catch(() => (sessions = []));
	}

	$effect(() => {
		load();
		// The session list changed elsewhere, a favorite among it.
		window.addEventListener('reach:sessions-changed', load);
		// The session list reloaded: a session was deleted, restored, saved or imported.
		const loaded = (e: Event) => (sessions = (e as CustomEvent<SessionConfig[]>).detail);
		window.addEventListener('reach:sessions-loaded', loaded);
		return () => {
			window.removeEventListener('reach:sessions-changed', load);
			window.removeEventListener('reach:sessions-loaded', loaded);
		};
	});

	// Favorites (they sync with the session), by name.
	let favorites = $derived(
		sessions.filter((s) => s.favorite).sort((a, b) => a.name.localeCompare(b.name))
	);

	// Sessions used lately on this device, less those already in Favorites;
	// before either, the first few saved.
	let shown = $derived.by(() => {
		const byId = new Map(sessions.map((s) => [s.id, s]));
		const recent = recentSessionIds()
			.map((id) => byId.get(id))
			.filter((s): s is SessionConfig => !!s && !s.favorite);
		if (recent.length) return { recent: true, list: recent.slice(0, 5) };
		if (favorites.length) return { recent: true, list: [] };
		return { recent: false, list: [...sessions].sort((a, b) => a.name.localeCompare(b.name)).slice(0, 5) };
	});

	function connect(s: SessionConfig): void {
		requestSessionAction({ kind: 'connect', sessionId: s.id });
	}

	/** As in the session list: with double-click to open (Settings >
	 *  General) a mouse click only focuses the row; Enter, Space and a tap
	 *  still connect. */
	function onRowClick(e: MouseEvent, s: SessionConfig): void {
		if (settings.doubleClickToOpen && e.detail > 0 && (e as PointerEvent).pointerType !== 'touch') {
			(e.currentTarget as HTMLElement).focus();
			return;
		}
		connect(s);
	}

	function onRowDouble(s: SessionConfig): void {
		if (settings.doubleClickToOpen) connect(s);
	}

	async function toggleFavorite(s: SessionConfig): Promise<void> {
		const on = !s.favorite;
		try {
			await sessionSetFavorite([s.id], on);
			sessions = sessions.map((x) => (x.id === s.id ? { ...x, favorite: on } : x));
			window.dispatchEvent(new CustomEvent('reach:sessions-changed'));
		} catch (err) {
			addToast(String(err), 'error');
		}
	}

	function connectTyped(): void {
		if (!typed) return;
		requestSessionAction({ kind: 'quick-connect', prefill: typed });
		address = '';
	}

	const localShell = !isMobile();
</script>

<div class="start">
	<div class="column">
		<header>
			<svg width="28" height="28" viewBox="0 0 24 24" fill="none" class="mark" aria-hidden="true">
				<path d="M4 17l6-5-6-5M12 19h8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
			</svg>
			<h1>{t('start.title')}</h1>
			<p>{t('start.subtitle')}</p>
		</header>

		<form class="connect" onsubmit={(e) => { e.preventDefault(); connectTyped(); }}>
			<input
				bind:value={address}
				placeholder={t('start.address_placeholder')}
				aria-label={t('start.address_placeholder')}
				autocomplete="off"
				autocapitalize="off"
				spellcheck="false"
			/>
			<button type="submit" disabled={!typed}>{t('start.connect')}</button>
		</form>

		{#snippet row(s: SessionConfig)}
			<li class="row">
				<button
					class="session"
					onclick={(e) => onRowClick(e, s)}
					ondblclick={() => onRowDouble(s)}
					title={t(settings.doubleClickToOpen ? 'session.double_click_connect_to' : 'session.connect_to', { name: s.name })}
				>
					<span class="name">{s.name}</span>
					<span class="addr">{sessionAddress(s)}</span>
					<svg width="14" height="14" viewBox="0 0 24 24" fill="none" class="go" aria-hidden="true">
						<path d="M9 6l6 6-6 6" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
					</svg>
				</button>
				<button
					class="star"
					class:on={s.favorite}
					onclick={() => void toggleFavorite(s)}
					title={t(s.favorite ? 'session.remove_favorite' : 'session.add_favorite')}
					aria-label={t(s.favorite ? 'session.remove_favorite' : 'session.add_favorite')}
					aria-pressed={!!s.favorite}
				>
					<svg width="14" height="14" viewBox="0 0 24 24" fill={s.favorite ? 'currentColor' : 'none'} aria-hidden="true">
						<path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" />
					</svg>
				</button>
			</li>
		{/snippet}

		{#if favorites.length}
			<section>
				<h2>{t('start.favorites')}</h2>
				<ul>
					{#each favorites as s (s.id)}
						{@render row(s)}
					{/each}
				</ul>
			</section>
		{/if}

		{#if shown.list.length}
			<section>
				<h2>{shown.recent ? t('start.recent') : t('start.saved')}</h2>
				<ul>
					{#each shown.list as s (s.id)}
						{@render row(s)}
					{/each}
				</ul>
			</section>
		{/if}

		<!-- A list like Recent above it, not a row of buttons that wrapped one
		     onto a line of its own: every action whole, its shortcut at the end. -->
		<section>
			<h2>{t('start.actions')}</h2>
			<ul>
				{#if localShell}
					<li>
						<button class="action" onclick={() => createTab('local')}>
							<svg width="14" height="14" viewBox="0 0 24 24" fill="none" class="icon" aria-hidden="true"><path d="M5 8l4 4-4 4M12 16h7" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" /></svg>
							<span class="label">{t('start.local')}</span>
							{#if actionLabel('tab.new')}<kbd>{actionLabel('tab.new')}</kbd>{/if}
						</button>
					</li>
				{/if}
				<li>
					<button class="action" onclick={() => requestSessionAction({ kind: 'new-session' })}>
						<svg width="14" height="14" viewBox="0 0 24 24" fill="none" class="icon" aria-hidden="true"><path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="2" stroke-linecap="round" /></svg>
						<span class="label">{t('session.new_session')}</span>
						{#if actionLabel('session.new')}<kbd>{actionLabel('session.new')}</kbd>{/if}
					</button>
				</li>
				<li>
					<button class="action" onclick={openPalette}>
						<svg width="14" height="14" viewBox="0 0 24 24" fill="none" class="icon" aria-hidden="true"><circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="2" /><path d="M20 20l-3.5-3.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" /></svg>
						<span class="label">{t('palette.title')}</span>
						{#if actionLabel('app.palette')}<kbd>{actionLabel('app.palette')}</kbd>{/if}
					</button>
				</li>
			</ul>
		</section>
	</div>
</div>

<style>
	.start {
		flex: 1;
		display: flex;
		justify-content: center;
		overflow-y: auto;
		padding: clamp(var(--space-4), 8dvh, 96px) var(--space-4) var(--space-5);
	}

	.column {
		width: min(520px, 100%);
		display: flex;
		flex-direction: column;
		gap: var(--space-5);
	}

	header {
		display: flex;
		flex-direction: column;
		gap: var(--space-2);
	}

	.mark {
		color: var(--color-accent);
		margin-bottom: var(--space-1);
	}

	h1 {
		margin: 0;
		font-size: var(--text-xl);
		font-weight: 600;
		letter-spacing: -0.01em;
		color: var(--color-text-primary);
	}

	header p {
		margin: 0;
		font-size: var(--text-sm);
		line-height: 1.5;
		color: var(--color-text-secondary);
	}

	.connect {
		display: flex;
		gap: var(--space-2);
	}

	.connect input {
		flex: 1;
		min-width: 0;
		height: 40px;
		padding: 0 var(--space-3);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		background: var(--color-bg-secondary);
		color: var(--color-text-primary);
		font-family: var(--font-mono);
		font-size: var(--text-sm);
		outline: none;
		transition: border-color var(--duration-default) var(--ease-default);
	}

	.connect input:focus {
		border-color: var(--color-accent);
	}

	.connect input::placeholder {
		color: var(--color-text-tertiary);
		font-family: var(--font-sans);
	}

	.connect button {
		flex-shrink: 0;
		height: 40px;
		padding: 0 var(--space-4);
		border: none;
		border-radius: var(--radius-btn);
		background: var(--color-accent-fill);
		color: #fff;
		font-family: var(--font-sans);
		font-size: var(--text-sm);
		font-weight: 500;
		cursor: pointer;
		transition: opacity var(--duration-default) var(--ease-default);
	}

	.connect button:disabled {
		opacity: 0.4;
		cursor: default;
	}

	h2 {
		margin: 0 0 var(--space-2);
		font-size: var(--text-2xs);
		font-weight: 600;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--color-text-tertiary);
	}

	ul {
		margin: 0;
		padding: 0;
		list-style: none;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-card);
		overflow: hidden;
	}

	li + li {
		border-top: 1px solid var(--color-border);
	}

	.row {
		display: flex;
		align-items: stretch;
	}

	.session {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		flex: 1;
		min-width: 0;
		min-height: 44px;
		padding: 0 var(--space-3) 0 var(--space-4);
		border: none;
		background: transparent;
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: var(--text-sm);
		text-align: left;
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.session:hover,
	.session:focus-visible {
		background: var(--color-surface-hover);
		outline: none;
	}

	.name {
		flex-shrink: 0;
		max-width: 45%;
		font-weight: 500;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.addr {
		flex: 1;
		min-width: 0;
		color: var(--color-text-secondary);
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.go {
		flex-shrink: 0;
		color: var(--color-text-tertiary);
		opacity: 0;
		transition: opacity var(--duration-default) var(--ease-default);
	}

	.session:hover .go,
	.session:focus-visible .go {
		opacity: 1;
	}

	.star {
		flex-shrink: 0;
		display: flex;
		align-items: center;
		justify-content: center;
		width: 40px;
		border: none;
		background: transparent;
		color: var(--color-text-tertiary);
		cursor: pointer;
		opacity: 0;
		transition: opacity var(--duration-default) var(--ease-default), color var(--duration-default) var(--ease-default);
	}

	.star.on {
		color: var(--color-accent);
		opacity: 1;
	}

	.row:hover .star,
	.star:focus-visible {
		opacity: 1;
		outline: none;
	}

	.star:hover {
		color: var(--color-accent);
	}

	.action {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		width: 100%;
		min-height: 40px;
		padding: 0 var(--space-4);
		border: none;
		background: transparent;
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: var(--text-sm);
		text-align: left;
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.action:hover,
	.action:focus-visible {
		background: var(--color-surface-hover);
		outline: none;
	}

	.icon {
		flex-shrink: 0;
		color: var(--color-text-tertiary);
	}

	.label {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	kbd {
		font-family: var(--font-mono);
		font-size: var(--text-2xs);
		color: var(--color-text-tertiary);
	}

	/* A phone: no keys to learn, and room for a thumb. */
	@media (pointer: coarse) {
		kbd {
			display: none;
		}

		.action {
			min-height: 48px;
		}

		.go,
		.star {
			opacity: 1;
		}
	}
</style>
