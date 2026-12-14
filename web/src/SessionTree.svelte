<!--
	The session list, as on the desktop: each vault with its folders nested,
	folder icons and colours, OS logos, favourites and tag markers. A click
	(or Enter) connects. Folders open and close, and stay so in this browser.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import FolderIcon from '#lib/components/sessions/FolderIcon.svelte';
	import DistroIcon from '#lib/components/sessions/DistroIcon.svelte';
	import TagMarker from '#lib/components/tags/TagMarker.svelte';
	import { getDistroIcon } from '#lib/data/distro-icons.js';
	import { MAX_MARKERS, markersFor, type VaultTagStyles } from '#lib/sessions/tags.js';
	import { buildTree, matcher, type Action, type Node, type Target } from './lib/tree';
	import type { Folder, Session, VaultView } from './lib/vault';

	interface Props {
		vaults: VaultView[];
		search: string;
		/** Kinds the browser can open; the rest show greyed. */
		connectable: Set<string>;
		/** Saved sessions with a tab open, and the one on screen. */
		open: Set<string>;
		current: string | null;
		onopen: (session: Session, vault: VaultView) => void;
		/** A menu action on a session, folder or vault (only offered when it can be written). */
		onaction?: (action: Action, target: Target) => void;
	}

	let { vaults, search = $bindable(), connectable, open, current, onopen, onaction }: Props = $props();

	/** The open menu: where, and for what. */
	let menu = $state<{ x: number; y: number; target: Target } | null>(null);

	function writable(vault: VaultView): boolean {
		return !!onaction && !!vault.source && !vault.readOnly && !vault.error;
	}

	/** A menu at all: a vault that opened (a read-only one still shows its
	 *  credentials, keys, Trash and tags). */
	function menuable(target: Target): boolean {
		if (!onaction || target.vault.error || !target.vault.source) return false;
		return writable(target.vault) || (!target.session && !target.folder) || (!!target.session && connectable.has(target.session.kind));
	}

	function openMenu(event: MouseEvent, target: Target) {
		if (!menuable(target)) return;
		event.preventDefault();
		menu = { x: Math.min(event.clientX, innerWidth - 220), y: Math.min(event.clientY, innerHeight - 340), target };
	}

	// A long press opens the menu on touch screens; iOS Safari sends no
	// contextmenu event for one.
	let press: { timer: ReturnType<typeof setTimeout>; x: number; y: number } | null = null;
	let pressed = false;

	function holdStart(event: PointerEvent, target: Target) {
		pressed = false;
		if (event.pointerType !== 'touch' || !menuable(target)) return;
		holdEnd();
		const { clientX: x, clientY: y } = event;
		press = {
			x,
			y,
			timer: setTimeout(() => {
				press = null;
				pressed = true;
				menu = { x: Math.min(x, innerWidth - 220), y: Math.min(y, innerHeight - 340), target };
			}, 500)
		};
	}

	function holdMove(event: PointerEvent) {
		if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > 10) holdEnd();
	}

	function holdEnd() {
		if (press) clearTimeout(press.timer);
		press = null;
	}

	/** The click that ends a long press only opened the menu. */
	function afterHold(): boolean {
		const was = pressed;
		pressed = false;
		return was;
	}

	function act(action: Action) {
		const target = menu?.target;
		menu = null;
		if (target) onaction?.(action, target);
	}

	function folderEmpty(vault: VaultView, id: string): boolean {
		return !vault.sessions.some((s) => s.folderId === id) && !vault.folders.some((f) => f.parent_id === id);
	}

	const KEY = 'reachercm-web-collapsed';
	let collapsed = $state<Set<string>>(new Set(read()));

	function read(): string[] {
		try {
			const list = JSON.parse(localStorage.getItem(KEY) ?? '[]');
			return Array.isArray(list) ? list.filter((x) => typeof x === 'string') : [];
		} catch {
			return [];
		}
	}

	function toggle(id: string) {
		const next = new Set(collapsed);
		if (next.has(id)) next.delete(id);
		else next.add(id);
		collapsed = next;
		localStorage.setItem(KEY, JSON.stringify([...next]));
	}

	const keep = $derived(matcher(search));
	// While searching, every folder with a match shows open.
	const isOpen = (id: string) => !!keep || !collapsed.has(id);

	// The account's own looks apply everywhere; a shared vault's to its own items.
	const styles = $derived<VaultTagStyles[]>(
		vaults.map((v) => ({ vaultId: v.personal ? null : v.id, styles: v.tagStyles }))
	);

	const shown = $derived(
		vaults.map((vault) => ({ vault, tree: vault.error ? null : buildTree(vault.folders, vault.sessions, keep) }))
	);

	const favorites = $derived(
		vaults.flatMap((vault) => vault.sessions.filter((s) => s.favorite && (!keep || keep(s))).map((session) => ({ session, vault })))
	);

	const nothing = $derived(!!keep && shown.every(({ tree }) => !tree || (tree.roots.length === 0 && tree.loose.length === 0)));

	function address(s: Session): string {
		const host = s.host + (s.port && s.port !== defaultPort(s.kind) ? `:${s.port}` : '');
		return s.username && host ? `${s.username}@${host}` : host;
	}

	function defaultPort(kind: string): number {
		return kind === 'ssh' ? 22 : kind === 'telnet' ? 23 : kind === 'rdp' ? 3389 : kind === 'vnc' ? 5900 : 0;
	}
</script>

{#snippet row(s: Session, vault: VaultView, depth: number)}
	{@const can = connectable.has(s.kind)}
	{@const markers = markersFor(styles, s.tags, vault.personal ? null : vault.id)}
	<button
		class="session"
		class:open={open.has(s.id)}
		class:current={current === s.id}
		class:unavailable={!can}
		style:padding-left="{10 + depth * 14}px"
		title={can ? `${s.name}\n${address(s)}` : t('web.list_unavailable')}
		aria-disabled={!can}
		onclick={() => !afterHold() && can && onopen(s, vault)}
		oncontextmenu={(e) => openMenu(e, { vault, session: s })}
		onpointerdown={(e) => holdStart(e, { vault, session: s })}
		onpointermove={holdMove}
		onpointerup={holdEnd}
		onpointercancel={holdEnd}
	>
		<span class="os" aria-hidden="true">
			{#if getDistroIcon(s.os)}
				<DistroIcon osId={s.os} size={16} />
			{:else}
				<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
					{#if s.kind === 'rdp' || s.kind === 'vnc' || s.kind === 'spice'}
						<rect x="3" y="4" width="18" height="12" rx="2" /><path d="M8 20h8M12 16v4" />
					{:else if s.kind === 'telnet'}
						<rect x="3" y="5" width="18" height="14" rx="2" /><path d="M7 10l3 2-3 2M12 14h5" />
					{:else if s.kind === 'web'}
						<circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3c2.5 2.6 3.8 5.6 3.8 9s-1.3 6.4-3.8 9c-2.5-2.6-3.8-5.6-3.8-9S9.5 5.6 12 3z" />
					{:else if s.kind === 'ftp' || s.kind === 's3'}
						<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
					{:else}
						<rect x="3" y="4" width="18" height="7" rx="1.5" /><rect x="3" y="13" width="18" height="7" rx="1.5" /><path d="M7 7.5h.01M7 16.5h.01" />
					{/if}
				</svg>
			{/if}
		</span>
		<span class="text">
			<span class="name-row">
				<span class="name">{s.name}</span>
				{#if s.favorite}
					<svg class="fav" width="10" height="10" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
						<path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z" />
					</svg>
				{/if}
				{#if markers.length}
					<span class="markers" title={markers.map((m) => m.tag).join(', ')}>
						{#each markers.slice(0, MAX_MARKERS) as m (m.tag)}
							<TagMarker shape={m.shape} color={m.color} size={8} title={m.tag} />
						{/each}
					</span>
				{/if}
			</span>
			<span class="sub">{address(s)}</span>
		</span>
		{#if s.kind !== 'ssh'}
			<span class="kind">{s.kind.toUpperCase()}</span>
		{/if}
	</button>
{/snippet}

{#snippet folder(node: Node, vault: VaultView, depth: number)}
	{@const id = `${vault.id}/${node.folder.id}`}
	<button
		class="folder"
		style:padding-left="{6 + depth * 14}px"
		aria-expanded={isOpen(id)}
		onclick={() => !afterHold() && toggle(id)}
		oncontextmenu={(e) => openMenu(e, { vault, folder: node.folder })}
		onpointerdown={(e) => holdStart(e, { vault, folder: node.folder })}
		onpointermove={holdMove}
		onpointerup={holdEnd}
		onpointercancel={holdEnd}
	>
		<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
		<FolderIcon icon={node.folder.icon} color={node.folder.color} size={14} />
		<span class="name">{node.folder.name}</span>
		<span class="count">{node.total}</span>
	</button>
	{#if isOpen(id)}
		{#each node.children as child (child.folder.id)}
			{@render folder(child, vault, depth + 1)}
		{/each}
		{#each node.sessions as s (s.id)}
			{@render row(s, vault, depth + 1)}
		{/each}
	{/if}
{/snippet}

<div class="tree">
	<input class="search" type="search" placeholder={t('web.search')} aria-label={t('web.search')} bind:value={search} />
	<div class="list">
		{#if vaults.length === 0}
			<p class="muted">{t('web.no_vaults')}</p>
		{/if}
		{#if favorites.length}
			{@const id = 'favorites'}
			<button class="vault" aria-expanded={isOpen(id)} onclick={() => toggle(id)}>
				<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
				<span class="name">{t('web.list_favorites')}</span>
			</button>
			{#if isOpen(id)}
				{#each favorites as f (f.vault.id + f.session.id)}
					{@render row(f.session, f.vault, 0)}
				{/each}
			{/if}
		{/if}
		{#each shown as { vault, tree } (vault.id)}
			{@const id = `vault:${vault.id}`}
			<div class="vault-row">
				<button class="vault" aria-expanded={isOpen(id)} onclick={() => toggle(id)} oncontextmenu={(e) => openMenu(e, { vault })}>
					<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
					<span class="name">{vault.name || t('web.vault_unnamed')}</span>
					{#if vault.organization}<span class="org">{vault.organization}</span>{/if}
					{#if vault.readOnly}<span class="org">{t('web.edit_viewer')}</span>{/if}
				</button>
				{#if onaction && !vault.error && vault.source}
					<button class="add" title={t('web.edit_more')} aria-label={t('web.edit_more')} onclick={(e) => openMenu(e, { vault })}>⋯</button>
				{/if}
			</div>
			{#if isOpen(id)}
				{#if vault.error}
					<p class="error">{t(vault.error)}</p>
				{:else if tree && tree.roots.length === 0 && tree.loose.length === 0}
					{#if !keep}<p class="muted">{t('web.no_sessions')}</p>{/if}
				{:else if tree}
					{#each tree.roots as node (node.folder.id)}
						{@render folder(node, vault, 0)}
					{/each}
					{#each tree.loose as s (s.id)}
						{@render row(s, vault, 0)}
					{/each}
				{/if}
			{/if}
		{/each}
		{#if nothing}
			<p class="muted">{t('web.no_matches')}</p>
		{/if}
	</div>
</div>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (menu = null)} />
{#if menu}
	{@const target = menu.target}
	{@const canWrite = writable(target.vault)}
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div class="backdrop" onclick={() => (menu = null)} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></div>
	<div class="menu" role="menu" style:left="{menu.x}px" style:top="{menu.y}px">
		{#if target.session}
			{#if connectable.has(target.session.kind)}
				<button role="menuitem" onclick={() => act('connect')}>{t('web.connect')}</button>
			{/if}
			{#if canWrite}
				<button role="menuitem" onclick={() => act('edit')}>{t('web.edit_session')}</button>
				<button role="menuitem" onclick={() => act('duplicate')}>{t('web.edit_duplicate')}</button>
				<button role="menuitem" class="danger" onclick={() => act('trash')}>{t('web.edit_trash')}</button>
			{/if}
		{:else}
			{#if canWrite}
				<button role="menuitem" onclick={() => act('new-session')}>{t('web.edit_new_session')}</button>
				<button role="menuitem" onclick={() => act('new-folder')}>{t('web.edit_new_folder')}</button>
			{/if}
			{#if target.folder && canWrite}
				<button role="menuitem" onclick={() => act('rename')}>{t('web.edit_rename')}</button>
				{#if folderEmpty(target.vault, target.folder.id)}
					<button role="menuitem" class="danger" onclick={() => act('delete-folder')}>{t('web.edit_delete_folder')}</button>
				{/if}
			{/if}
			{#if !target.folder}
				{#if canWrite}<hr />{/if}
				<button role="menuitem" onclick={() => act('credentials')}>{t('web.vault_credentials')}…</button>
				{#if target.vault.personal}<button role="menuitem" onclick={() => act('keys')}>{t('web.vault_keys')}…</button>{/if}
				<button role="menuitem" onclick={() => act('vault-trash')}>{t('web.vault_trash')}{target.vault.trash?.length ? ` (${target.vault.trash.length})` : ''}…</button>
				<button role="menuitem" onclick={() => act('tags')}>{t('web.vault_tags')}…</button>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.vault-row {
		display: flex;
		align-items: center;
		margin-top: 8px;
	}
	.vault-row:first-child {
		margin-top: 0;
	}
	.vault-row .vault {
		flex: 1;
		min-width: 0;
	}
	.add {
		width: auto;
		flex-shrink: 0;
		border: none;
		background: none;
		padding: 2px 8px;
		color: var(--text-2);
		cursor: pointer;
		font-size: 15px;
		line-height: 1;
	}
	.add:hover {
		color: inherit;
	}
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 20;
	}
	.menu {
		position: fixed;
		z-index: 21;
		min-width: 200px;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		box-shadow: 0 8px 24px rgba(0, 0, 0, 0.25);
		padding: 4px;
		display: flex;
		flex-direction: column;
	}
	.menu button {
		text-align: left;
		border: none;
		background: none;
		padding: 7px 10px;
		border-radius: 5px;
		font-size: 13px;
		cursor: pointer;
		color: inherit;
	}
	.menu button:hover,
	.menu button:focus-visible {
		background: var(--bg-3, rgba(127, 127, 127, 0.15));
	}
	.menu hr {
		border: none;
		border-top: 1px solid var(--border);
		margin: 4px 0;
	}
	.menu .danger {
		color: var(--danger, #d33);
	}
	.tree {
		display: flex;
		flex-direction: column;
		min-height: 0;
		height: 100%;
	}
	.search {
		margin: 0 0 8px;
	}
	.list {
		overflow-y: auto;
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	button {
		display: flex;
		align-items: center;
		gap: 7px;
		width: 100%;
		text-align: left;
		border: none;
		background: none;
		border-radius: 6px;
		padding: 5px 8px;
		color: var(--text);
		min-width: 0;
	}
	button:hover {
		background: var(--bg-3);
	}
	button:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
	}
	.vault {
		font-weight: 600;
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--text-2);
	}
	.org {
		font-weight: normal;
		text-transform: none;
		letter-spacing: 0;
		margin-left: auto;
		font-size: 11px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.chevron {
		flex-shrink: 0;
		color: var(--text-2);
		transition: transform 120ms ease;
	}
	.chevron.turned {
		transform: rotate(90deg);
	}
	.folder .name {
		flex: 1;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}
	.count {
		font-size: 11px;
		color: var(--text-2);
	}
	.session.open {
		background: color-mix(in srgb, var(--accent) 10%, transparent);
	}
	.session.current {
		background: color-mix(in srgb, var(--accent) 22%, transparent);
	}
	.session.unavailable {
		opacity: 0.5;
		cursor: default;
	}
	.os {
		width: 18px;
		display: inline-flex;
		justify-content: center;
		flex-shrink: 0;
		color: var(--text-2);
	}
	.text {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.name-row {
		display: flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
	}
	.sub {
		font-size: 11.5px;
		color: var(--text-2);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: ui-monospace, monospace;
	}
	.fav {
		color: var(--color-warning);
		flex-shrink: 0;
	}
	.markers {
		display: inline-flex;
		gap: 3px;
		flex-shrink: 0;
	}
	.kind {
		font-size: 10px;
		color: var(--text-2);
		border: 1px solid var(--border);
		border-radius: 4px;
		padding: 0 4px;
		flex-shrink: 0;
	}
	.muted {
		color: var(--text-2);
		margin: 4px 10px;
	}
	.error {
		color: var(--danger);
		margin: 4px 10px;
	}
</style>
