<!--
	The Credentials tab beside Sessions, as on the desktop: every opened
	vault's saved credentials, by vault, in their folders. A click edits one
	(in its vault's page); "+" adds one, the folder button a folder. Folders
	and credentials have a menu (right click, long press) and can be dragged
	into folders with a mouse.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import FolderIcon from '#lib/components/sessions/FolderIcon.svelte';
	import { canMoveFolder, credentialFolderChange, deleteCredentialFolder, moveCredentials } from './lib/bulk';
	import { EditError, type Change } from './lib/edit';
	import { vaultLabel } from './lib/tree';
	import type { CredentialFolder, VaultView } from './lib/vault';

	interface Props {
		vaults: VaultView[];
		search: string;
		/** Edit a credential (its id), or add one (null, in `folderId`), in a vault. */
		onopen: (vault: VaultView, credentialId: string | null, folderId?: string | null) => void;
		/** A folder's name, parent and icon (null: a new one under `parentId`). */
		onfolder?: (vault: VaultView, folder: CredentialFolder | null, parentId: string | null) => void;
		onwrite?: (vault: VaultView, changes: Change[]) => Promise<void>;
	}
	let { vaults, search = $bindable(), onopen, onfolder, onwrite }: Props = $props();

	const query = $derived(search.trim().toLowerCase());
	let error = $state('');

	function writable(vault: VaultView): boolean {
		return !!vault.source && !vault.readOnly && !vault.error;
	}

	interface Group {
		folder: CredentialFolder;
		children: Group[];
		list: Record<string, any>[];
		total: number;
	}

	const byName = (a: { name?: unknown }, b: { name?: unknown }) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true });

	/** A vault's credentials in their folders; a search shows only matches and where they are. */
	function grouped(vault: VaultView) {
		const folders = vault.credentialFolders ?? [];
		const known = new Set(folders.map((f) => f.id));
		const all = [...vault.credentials.values()]
			.filter((c) => typeof c.id === 'string')
			.filter((c) => !query || [c.name, c.username, c.domain].some((v) => typeof v === 'string' && v.toLowerCase().includes(query)))
			.sort(byName);
		const inFolder = (id: string | null) => all.filter((c) => (typeof c.folder_id === 'string' && known.has(c.folder_id) ? c.folder_id : null) === id);
		const seen = new Set<string>();
		const build = (parent: string | null): Group[] =>
			folders
				.filter((f) => (f.parent_id && known.has(f.parent_id) ? f.parent_id : null) === parent && !seen.has(f.id))
				.map((folder) => {
					seen.add(folder.id);
					const children = build(folder.id);
					const list = inFolder(folder.id);
					return { folder, children, list, total: list.length + children.reduce((n, c) => n + c.total, 0) };
				})
				.filter((g) => !query || g.total > 0);
		return { groups: build(null), loose: inFolder(null), count: all.length };
	}

	const shown = $derived(
		vaults
			.filter((v) => !v.error)
			.map((vault) => ({ vault, ...grouped(vault) }))
			.filter(({ vault, count }) => count > 0 || (!query && writable(vault)))
	);

	// Folders open and close, and stay so in this browser.
	const KEY = 'reachercm-web-credential-folders-closed';
	let closed = $state<Set<string>>(new Set(readClosed()));
	function readClosed(): string[] {
		try {
			const list = JSON.parse(localStorage.getItem(KEY) ?? '[]');
			return Array.isArray(list) ? list.filter((x) => typeof x === 'string') : [];
		} catch {
			return [];
		}
	}
	function toggle(id: string) {
		const next = new Set(closed);
		if (next.has(id)) next.delete(id);
		else next.add(id);
		closed = next;
		localStorage.setItem(KEY, JSON.stringify([...next]));
	}
	const isOpen = (id: string) => !!query || !closed.has(id);

	async function write(vault: VaultView, changes: Change[]) {
		if (!onwrite || !changes.length) return;
		error = '';
		try {
			await onwrite(vault, changes);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		}
	}

	// ---- Menu (right click, long press, ⋯) ----

	type MenuTarget = { vault: VaultView; folder?: CredentialFolder; credential?: Record<string, any> };
	let menu = $state<{ x: number; y: number; target: MenuTarget; page: 'main' | 'move' } | null>(null);

	function openMenu(event: MouseEvent, target: MenuTarget) {
		if (!writable(target.vault) || !onwrite) return;
		event.preventDefault();
		event.stopPropagation();
		menu = { x: Math.min(event.clientX, innerWidth - 230), y: Math.min(event.clientY, innerHeight - 300), target, page: 'main' };
	}

	let press: { timer: ReturnType<typeof setTimeout>; x: number; y: number } | null = null;
	let pressed = false;
	/** When a long press opened the menu: the finger's release that follows
	 *  must not close it again. */
	let heldAt = 0;
	function holdStart(event: PointerEvent, target: MenuTarget) {
		pressed = false;
		if (event.pointerType !== 'touch' || !writable(target.vault) || !onwrite) return;
		holdEnd();
		const { clientX: x, clientY: y } = event;
		press = {
			x,
			y,
			timer: setTimeout(() => {
				press = null;
				pressed = true;
				heldAt = Date.now();
				menu = { x: Math.min(x, innerWidth - 230), y: Math.min(y, innerHeight - 300), target, page: 'main' };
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
	function afterHold(): boolean {
		const was = pressed;
		pressed = false;
		return was;
	}

	/** A folder's path from the top, "Servers / Lab". */
	function pathOf(vault: VaultView, id: string): string {
		const byId = new Map((vault.credentialFolders ?? []).map((f) => [f.id, f]));
		const names: string[] = [];
		const seen = new Set<string>();
		let current: string | null = id;
		while (current && !seen.has(current)) {
			seen.add(current);
			const f = byId.get(current);
			if (!f) break;
			names.unshift(f.name);
			current = f.parent_id;
		}
		return names.join(' / ');
	}

	function folderTargets(vault: VaultView): { id: string; path: string }[] {
		return (vault.credentialFolders ?? []).map((f) => ({ id: f.id, path: pathOf(vault, f.id) })).sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	}

	async function moveFolderTo(vault: VaultView, folder: CredentialFolder, parentId: string | null) {
		menu = null;
		if (!canMoveFolder(vault.credentialFolders ?? [], folder.id, parentId)) return;
		const raw = $state.snapshot(folder.raw) as Record<string, any>;
		if (parentId) raw.parent_id = parentId;
		else delete raw.parent_id;
		await write(vault, [credentialFolderChange(raw, folder.recordId)]);
	}

	async function deleteFolder(vault: VaultView, folder: CredentialFolder) {
		menu = null;
		const credentials = [...vault.credentials.values()].filter((c) => c.folder_id === folder.id).length;
		const folders = (vault.credentialFolders ?? []).filter((f) => f.parent_id === folder.id).length;
		const parent = folder.parent_id ? pathOf(vault, folder.parent_id) : t('credential.folder_top');
		const message = `${t('folder.delete_title', { name: folder.name })}\n\n${t('folder.delete_message')} ${t('credential.folder_delete_note', { credentials: String(credentials), folders: String(folders), parent })}`;
		if (!confirm(message)) return;
		await write(vault, deleteCredentialFolder(vault, folder.id));
	}

	// ---- Drag and drop (mouse) ----

	const fine = typeof matchMedia === 'function' && matchMedia('(pointer: fine)').matches;
	let drag = $state<{ vault: VaultView; credential?: string; folder?: CredentialFolder } | null>(null);
	let over = $state<string | null>(null);

	function canDrop(vault: VaultView, folderId: string | null): boolean {
		if (!drag || drag.vault.id !== vault.id) return false;
		if (drag.folder) return drag.folder.id !== folderId && (drag.folder.parent_id ?? null) !== folderId && canMoveFolder(vault.credentialFolders ?? [], drag.folder.id, folderId);
		const c = drag.credential ? vault.credentials.get(drag.credential) : undefined;
		return !!c && (c.folder_id ?? null) !== folderId;
	}

	function dragOver(event: DragEvent, vault: VaultView, folderId: string | null) {
		if (!canDrop(vault, folderId)) return;
		event.preventDefault();
		over = folderId ?? `vault:${vault.id}`;
	}

	async function dropOn(event: DragEvent, vault: VaultView, folderId: string | null) {
		event.preventDefault();
		const ok = canDrop(vault, folderId);
		const d = drag;
		drag = null;
		over = null;
		if (!ok || !d) return;
		if (d.folder) await moveFolderTo(vault, d.folder, folderId);
		else if (d.credential) await write(vault, moveCredentials(vault, [d.credential], folderId));
	}
</script>

{#snippet credentialRow(vault: VaultView, c: Record<string, any>, depth: number)}
	<button
		class="row"
		style:padding-left="{8 + depth * 14}px"
		draggable={fine && writable(vault) && !!onwrite ? 'true' : undefined}
		ondragstart={(e) => {
			drag = { vault, credential: String(c.id) };
			e.dataTransfer?.setData('text/plain', String(c.name));
		}}
		ondragend={() => ((drag = null), (over = null))}
		onclick={() => !afterHold() && onopen(vault, c.id)}
		oncontextmenu={(e) => openMenu(e, { vault, credential: c })}
		onpointerdown={(e) => holdStart(e, { vault, credential: c })}
		onpointermove={holdMove}
		onpointerup={holdEnd}
		onpointercancel={holdEnd}
	>
		<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
			{#if c.auth_method?.type === 'Key'}
				<circle cx="7.5" cy="15.5" r="4.5" /><path d="M10.7 12.3 21 2M16 7l3 3M18 5l2 2" />
			{:else}
				<circle cx="12" cy="8" r="4" /><path d="M4 21c0-4.4 3.6-8 8-8s8 3.6 8 8" />
			{/if}
		</svg>
		<span class="text">
			<span class="name">{c.name}</span>
			<span class="sub">{c.domain ? `${c.domain}\\` : ''}{c.username} · {c.auth_method?.type === 'Agent' ? t('credential.auth_agent') : c.auth_method?.type === 'Key' ? t('web.cred_uses_key') : t('web.cred_uses_password')}</span>
		</span>
	</button>
{/snippet}

{#snippet group(vault: VaultView, g: Group, depth: number)}
	{@const id = `${vault.id}/${g.folder.id}`}
	<button
		class="row folder"
		class:drop={over === g.folder.id}
		style:padding-left="{4 + depth * 14}px"
		aria-expanded={isOpen(id)}
		draggable={fine && writable(vault) && !!onwrite ? 'true' : undefined}
		ondragstart={(e) => {
			drag = { vault, folder: g.folder };
			e.dataTransfer?.setData('text/plain', g.folder.name);
		}}
		ondragend={() => ((drag = null), (over = null))}
		ondragover={(e) => dragOver(e, vault, g.folder.id)}
		ondragleave={() => over === g.folder.id && (over = null)}
		ondrop={(e) => dropOn(e, vault, g.folder.id)}
		onclick={() => !afterHold() && toggle(id)}
		oncontextmenu={(e) => openMenu(e, { vault, folder: g.folder })}
		onpointerdown={(e) => holdStart(e, { vault, folder: g.folder })}
		onpointermove={holdMove}
		onpointerup={holdEnd}
		onpointercancel={holdEnd}
	>
		<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
		<FolderIcon icon={g.folder.icon} color={g.folder.color} size={14} />
		<span class="name grow">{g.folder.name}</span>
		<span class="count">{g.total}</span>
	</button>
	{#if isOpen(id)}
		{#each g.children as child (child.folder.id)}{@render group(vault, child, depth + 1)}{/each}
		{#each g.list as c (c.id)}{@render credentialRow(vault, c, depth + 1)}{/each}
	{/if}
{/snippet}

<div class="creds">
	<input class="search" type="search" placeholder={t('web.search')} aria-label={t('web.search')} bind:value={search} />
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="list">
		{#if shown.length === 0}
			<p class="muted">{query ? t('web.cred_search_none') : t('web.cred_none')}</p>
		{/if}
		{#each shown as { vault, groups, loose, count } (vault.id)}
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<div
				class="vault-row"
				class:drop={over === `vault:${vault.id}`}
				ondragover={(e) => dragOver(e, vault, null)}
				ondragleave={() => over === `vault:${vault.id}` && (over = null)}
				ondrop={(e) => dropOn(e, vault, null)}
				oncontextmenu={(e) => openMenu(e, { vault })}
			>
				<span class="vault">{vaultLabel(vault)}{#if vault.organization}<span class="org">{vault.organization}</span>{/if}</span>
				{#if writable(vault)}
					{#if onfolder}
						<button class="add" title={t('credential.new_folder')} aria-label={t('credential.new_folder')} onclick={() => onfolder(vault, null, null)}>
							<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" /><path d="M12 11v5M9.5 13.5h5" /></svg>
						</button>
					{/if}
					<button class="add" title={t('web.cred_new')} aria-label={t('web.cred_new')} onclick={() => onopen(vault, null)}>+</button>
				{/if}
			</div>
			{#if count === 0 && !groups.length}
				<p class="muted none">{t('web.cred_none')}</p>
			{/if}
			{#each groups as g (g.folder.id)}{@render group(vault, g, 0)}{/each}
			{#each loose as c (c.id)}{@render credentialRow(vault, c, 0)}{/each}
		{/each}
	</div>
</div>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (menu = null)} />
{#if menu}
	{@const m = menu}
	{@const target = m.target}
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div class="backdrop sheetable" onclick={() => Date.now() - heldAt > 600 && (menu = null)} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></div>
	<div class="menu sheetable" role="menu" style:left="{m.x}px" style:top="{m.y}px">
		<div class="sheet-title">{target.credential ? String(target.credential.name) : target.folder ? target.folder.name : vaultLabel(target.vault)}</div>
		{#if m.page === 'move'}
			{@const moving = target.folder ?? null}
			<button role="menuitem" class="back" onclick={() => (m.page = 'main')}>‹ {target.credential ? t('credential.move_title', { name: String(target.credential.name) }) : `${t('folder.move')} ${moving?.name ?? ''}`}</button>
			<hr />
			<div class="scroll">
				<button
					role="menuitem"
					disabled={target.credential ? !target.credential.folder_id : !moving?.parent_id}
					onclick={() => (target.credential ? (menu = null, void write(target.vault, moveCredentials(target.vault, [String(target.credential.id)], null))) : moving && void moveFolderTo(target.vault, moving, null))}
				>{t('credential.folder_top')}</button>
				{#each folderTargets(target.vault).filter((f) => !moving || canMoveFolder(target.vault.credentialFolders ?? [], moving.id, f.id)) as f (f.id)}
					<button
						role="menuitem"
						disabled={target.credential ? target.credential.folder_id === f.id : moving?.parent_id === f.id}
						onclick={() => (target.credential ? (menu = null, void write(target.vault, moveCredentials(target.vault, [String(target.credential.id)], f.id))) : moving && void moveFolderTo(target.vault, moving, f.id))}
					>{f.path}</button>
				{/each}
			</div>
		{:else if target.credential}
			{@const c = target.credential}
			<button role="menuitem" onclick={() => { menu = null; onopen(target.vault, c.id); }}>{t('web.edit_session')}</button>
			<button role="menuitem" onclick={() => (m.page = 'move')}>{t('credential.move_to')}</button>
		{:else if target.folder}
			{@const f = target.folder}
			<button role="menuitem" onclick={() => { menu = null; onopen(target.vault, null, f.id); }}>{t('credential.new_here')}</button>
			<button role="menuitem" onclick={() => { menu = null; onfolder?.(target.vault, null, f.id); }}>{t('folder.new_subfolder')}</button>
			<button role="menuitem" onclick={() => { menu = null; onfolder?.(target.vault, f, f.parent_id); }}>{t('web.edit_folder_menu')}</button>
			<button role="menuitem" onclick={() => (m.page = 'move')}>{t('credential.move_to')}</button>
			<hr />
			<button role="menuitem" class="danger" onclick={() => void deleteFolder(target.vault, f)}>{t('folder.delete')}</button>
		{:else}
			<button role="menuitem" onclick={() => { menu = null; onopen(target.vault, null); }}>{t('web.cred_new')}</button>
			<button role="menuitem" onclick={() => { menu = null; onfolder?.(target.vault, null, null); }}>{t('credential.new_folder')}</button>
		{/if}
	</div>
{/if}

<style>
	.creds {
		display: flex;
		flex-direction: column;
		min-height: 0;
		flex: 1;
	}
	.search {
		margin-bottom: 8px;
	}
	.list {
		overflow-y: auto;
		min-height: 0;
		flex: 1;
	}
	.vault-row {
		display: flex;
		align-items: center;
		gap: 6px;
		margin-top: 10px;
		padding: 2px 4px;
	}
	.vault {
		flex: 1;
		font-weight: 600;
		font-size: 13px;
		display: flex;
		gap: 6px;
		align-items: center;
	}
	.org {
		font-weight: normal;
		font-size: 11px;
		color: var(--muted);
	}
	.add {
		padding: 0 8px;
		line-height: 20px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		text-align: left;
		background: none;
		border: none;
		border-radius: 6px;
		padding: 5px 8px;
		color: inherit;
		cursor: pointer;
	}
	.row:hover,
	.row:focus-visible {
		background: var(--bg-3, rgba(127, 127, 127, 0.15));
	}
	.text {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.name,
	.sub {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.sub {
		font-size: 12px;
		color: var(--muted);
	}
	.folder .grow {
		flex: 1;
	}
	.count {
		font-size: 11px;
		color: var(--muted);
	}
	.chevron {
		flex-shrink: 0;
		color: var(--muted);
		transition: transform 120ms ease;
	}
	.chevron.turned {
		transform: rotate(90deg);
	}
	.drop {
		outline: 2px dashed var(--accent);
		outline-offset: -2px;
	}
	.error {
		color: var(--danger);
		font-size: 12px;
		margin: 0 4px 6px;
	}
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 20;
	}
	.menu {
		position: fixed;
		z-index: 21;
		min-width: 210px;
		max-width: 300px;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		box-shadow: 0 8px 24px rgba(0, 0, 0, 0.25);
		padding: 4px;
		display: flex;
		flex-direction: column;
	}
	.menu .scroll {
		max-height: 240px;
		overflow-y: auto;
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
		color: inherit;
	}
	.menu button:hover:not(:disabled) {
		background: var(--bg-3, rgba(127, 127, 127, 0.15));
	}
	.menu button:disabled {
		opacity: 0.5;
	}
	.menu hr {
		border: none;
		border-top: 1px solid var(--border);
		margin: 4px 0;
	}
	.menu .danger {
		color: var(--danger, #d33);
	}
	.none {
		font-size: 12px;
		margin: 2px 8px;
	}
</style>
