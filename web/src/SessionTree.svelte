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
	import { hasTag, MAX_MARKERS, markersFor, uniqueTags, type VaultTagStyles } from '#lib/sessions/tags.js';
	import { recentSessionIds } from '#lib/state/recents.svelte.js';
	import { buildTree, matcher, vaultLabel, type Action, type BulkAction, type Node, type Picked, type Target } from './lib/tree';
	import { canMoveFolder, placeAt } from './lib/bulk';
	import { canReorder, FOLDER_SORTS, folderSortChange, LIST_SORTS, sortByNameChanges, stepChanges, type FolderSort, type ListSort } from './lib/order';
	import type { Change } from './lib/edit';
	import type { Folder, Session, VaultView } from './lib/vault';
	import { prefs } from './lib/prefs.svelte';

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
		/** The selected sessions: edit them, move them to a folder (`folderId`) or another vault, or trash them. */
		onbulk?: (action: BulkAction, picked: Picked[], folderId?: string | null) => void;
		/** Sessions dropped on a folder (null: the vault's top), or between
		 *  two sessions: `order` is then the folder's whole new order. */
		ondropsessions?: (vault: VaultView, sessions: Session[], folderId: string | null, order?: string[]) => void;
		/** A folder dropped on another (null: the top). */
		ondropfolder?: (vault: VaultView, folder: Folder, parentId: string | null) => void;
		/** Records to write for the order: Move up/down, a folder's sort, Sort by name once. */
		onorder?: (vault: VaultView, changes: Change[]) => void;
		/** Compare these sessions side by side. */
		oncompare?: (picked: Picked[]) => void;
		/** Open these sessions, each in a tab (after asking): those with a tag, or in a folder. */
		onopenall?: (picked: Picked[], from: { tag: string } | { folder: string }) => void;
		/** Run a command on these SSH sessions without tabs: those with a tag, or the selected ones ('' tag). */
		onrun?: (picked: Picked[], tag: string) => void;
		/** Connect to a host that is not saved. */
		onquick?: () => void;
	}

	let { vaults, search = $bindable(), connectable, open, current, onopen, onaction, onbulk, ondropsessions, ondropfolder, onorder, oncompare, onopenall, onrun, onquick }: Props = $props();

	// ---- The list's sort (kept in this browser, as the app keeps it per device) ----

	const SORT_KEY = 'reachercm-web-sort';
	let sort = $state<ListSort>(readSort());

	function readSort(): ListSort {
		try {
			const v = localStorage.getItem(SORT_KEY);
			return LIST_SORTS.some(([k]) => k === v) ? (v as ListSort) : 'default';
		} catch {
			return 'default';
		}
	}

	function setSort(next: ListSort) {
		sort = next;
		try {
			localStorage.setItem(SORT_KEY, next);
		} catch {
			// Not remembered; the list still sorts.
		}
	}

	/** A folder's own sort (null: it follows the list). */
	function folderSort(vault: VaultView, folderId: string | null): FolderSort {
		return folderId ? (vault.folders.find((f) => f.id === folderId)?.session_sort ?? null) : null;
	}

	/** The sessions shown beside this one (its folder's, or those in none), in the order on screen. */
	function siblingsOf(vault: VaultView, s: Session): Session[] {
		const tree = shown.find((x) => x.vault.id === vault.id)?.tree;
		if (!tree) return [];
		if (tree.loose.some((x) => x.id === s.id)) return tree.loose;
		const walk = (nodes: Node[]): Session[] | undefined => {
			for (const node of nodes) {
				if (node.sessions.some((x) => x.id === s.id)) return node.sessions;
				const found = walk(node.children);
				if (found) return found;
			}
			return undefined;
		};
		return walk(tree.roots) ?? [];
	}

	/** Can this session move a step in its folder (Move up/down)? */
	function steppable(vault: VaultView, s: Session): boolean {
		return !!onorder && writable(vault) && canReorder(folderSort(vault, s.folderId), sort, !!keep);
	}

	function moveStep(target: Target, step: -1 | 1) {
		menu = null;
		const { vault, session } = target;
		if (!session || !steppable(vault, session)) return;
		const changes = stepChanges(siblingsOf(vault, session), session.id, step, session.folderId ?? null);
		if (changes.length) onorder?.(vault, changes);
	}

	function setFolderSort(vault: VaultView, folder: Folder, next: FolderSort) {
		menu = null;
		if ((folder.session_sort ?? null) === next) return;
		onorder?.(vault, [folderSortChange(folder, next)]);
	}

	function sortFolderByName(vault: VaultView, folder: Folder) {
		menu = null;
		const changes = sortByNameChanges(vault.folders, vault.sessions, folder.id);
		// The list then shows the saved order, as in the app.
		setSort('default');
		if (changes.length) onorder?.(vault, changes);
	}

	// ---- Sessions with a tag (Open all, Run a command) ----

	/** Sessions with this tag in every vault that the browser can open, in the list's order. */
	function tagged(tag: string, sshOnly = false): Picked[] {
		const out: Picked[] = [];
		for (const vault of vaults) {
			if (vault.error) continue;
			const list = vault.sessions.filter((s) => hasTag(s.tags, tag) && connectable.has(s.kind) && (!sshOnly || isSsh(s)));
			for (const session of buildTree([], list, undefined, sort, recentSessionIds()).loose) out.push({ vault, session });
		}
		return out;
	}

	/** An SSH terminal session (not a files-only one): a command can run on it. */
	function isSsh(s: Session): boolean {
		return s.kind === 'ssh' && s.raw?.files !== 'sftp' && s.raw?.files !== 'scp';
	}

	function openTagged(tag: string) {
		menu = null;
		onopenall?.(tagged(tag), { tag });
	}

	function runTagged(tag: string) {
		menu = null;
		onrun?.(tagged(tag, true), tag);
	}

	/** Every session inside a folder that the browser can open, as the list shows them. */
	function openableInside(vault: VaultView, folderId: string): Picked[] {
		const tree = shown.find((x) => x.vault.id === vault.id)?.tree;
		const out: Picked[] = [];
		const walk = (node: Node, inside: boolean) => {
			const here = inside || node.folder.id === folderId;
			node.children.forEach((c) => walk(c, here));
			if (here) for (const session of node.sessions) if (connectable.has(session.kind)) out.push({ vault, session });
		};
		tree?.roots.forEach((n) => walk(n, false));
		return out;
	}

	/** What the menu shows: its main list, a session's tags, or a folder's sort. */
	let menuPage = $state<'main' | 'tags' | 'sort'>('main');

	// ---- Selecting several (Ctrl/Cmd+click, Shift+click, or Select sessions) ----

	let selected = $state<Set<string>>(new Set());
	/** Select mode: a click picks instead of connecting (phones, touch). */
	let selecting = $state(false);
	let anchor: string | null = null;
	const keyOf = (vault: VaultView, s: Session) => `${vault.id}\n${s.id}`;

	/** The selection, as the vaults are now (a session gone since drops out). */
	const picked = $derived.by(() => {
		const out: Picked[] = [];
		for (const vault of vaults) for (const session of vault.sessions) if (selected.has(keyOf(vault, session))) out.push({ vault, session });
		return out;
	});
	const pickedVaults = $derived(new Set(picked.map((p) => p.vault.id)));
	/** A folder holds sessions of one vault only. */
	const oneVault = $derived(pickedVaults.size === 1 ? picked[0].vault : null);

	/** The sessions in the order the list shows them, for Shift ranges. */
	const shownOrder = $derived.by(() => {
		const out: string[] = [];
		for (const { vault, tree } of shown) {
			if (!tree || !writable(vault) || !isOpen(`vault:${vault.id}`)) continue;
			const walk = (node: Node) => {
				if (!isOpen(`${vault.id}/${node.folder.id}`)) return;
				node.children.forEach(walk);
				for (const s of node.sessions) out.push(keyOf(vault, s));
			};
			tree.roots.forEach(walk);
			for (const s of tree.loose) out.push(keyOf(vault, s));
		}
		return out;
	});

	function toggleOne(key: string) {
		const next = new Set(selected);
		if (next.has(key)) next.delete(key);
		else next.add(key);
		selected = next;
		anchor = key;
	}

	function selectRange(to: string) {
		const a = shownOrder.indexOf(anchor ?? '');
		const b = shownOrder.indexOf(to);
		if (a < 0 || b < 0) return toggleOne(to);
		const next = new Set(selected);
		for (const key of shownOrder.slice(Math.min(a, b), Math.max(a, b) + 1)) next.add(key);
		selected = next;
	}

	function selectAll() {
		selected = new Set(shownOrder);
	}

	function stopSelecting() {
		selecting = false;
		selected = new Set();
		anchor = null;
	}

	/** Every session in a folder and the folders inside it. */
	function inside(vault: VaultView, folderId: string): Session[] {
		const ids = new Set([folderId]);
		let grew = true;
		while (grew) {
			grew = false;
			for (const f of vault.folders) if (f.parent_id && ids.has(f.parent_id) && !ids.has(f.id)) ids.add(f.id), (grew = true);
		}
		return vault.sessions.filter((s) => s.folderId && ids.has(s.folderId));
	}

	function rowClick(event: MouseEvent, s: Session, vault: VaultView) {
		if (afterHold()) return;
		const key = keyOf(vault, s);
		if (writable(vault) && (selecting || event.ctrlKey || event.metaKey)) {
			event.preventDefault();
			toggleOne(key);
			return;
		}
		if (writable(vault) && event.shiftKey && anchor) {
			event.preventDefault();
			selectRange(key);
			return;
		}
		if (selected.size) {
			selected = new Set();
			anchor = null;
		}
		// Open sessions with a double click (the synced setting): a mouse
		// click only picks the row, the dblclick opens it. Enter, Space and
		// a tap still open at once, as in the app.
		if (needsDouble(event)) {
			(event.currentTarget as HTMLElement | null)?.focus();
			return;
		}
		if (connectable.has(s.kind)) onopen(s, vault);
	}

	/** A mouse (or pen) click while double click opens; not a key or a tap. */
	function needsDouble(event: MouseEvent): boolean {
		return prefs.doubleClickToOpen && event.detail > 0 && (event as PointerEvent).pointerType !== 'touch';
	}

	function rowDouble(event: MouseEvent, s: Session, vault: VaultView) {
		if (!prefs.doubleClickToOpen || afterHold() || event.ctrlKey || event.metaKey || event.shiftKey) return;
		if (selecting && writable(vault)) return;
		if (connectable.has(s.kind)) onopen(s, vault);
	}

	/** What a menu on a selected session acts on: the selection, else the one. */
	function pickedFor(target: Target): Picked[] {
		if (target.session && selected.has(keyOf(target.vault, target.session)) && picked.length > 1) return picked;
		return target.session ? [{ vault: target.vault, session: target.session }] : [];
	}

	function bulk(action: BulkAction, list: Picked[], folderId?: string | null) {
		menu = null;
		onbulk?.(action, list, folderId);
	}

	/** Folders of the selection's vault, by path, for Move to. */
	function folderChoices(vault: VaultView): { id: string; path: string }[] {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const path = (f: Folder) => {
			const names: string[] = [];
			const seen = new Set<string>();
			let c: Folder | undefined = f;
			while (c && !seen.has(c.id)) {
				seen.add(c.id);
				names.unshift(c.name);
				c = c.parent_id ? byId.get(c.parent_id) : undefined;
			}
			return names.join(' / ');
		};
		return vault.folders.map((f) => ({ id: f.id, path: path(f) })).sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	}

	// ---- Drag and drop (mouse; touch uses the menus) ----

	const fine = typeof matchMedia === 'function' && matchMedia('(pointer: fine)').matches;
	let drag = $state<{ vault: VaultView; sessions?: Session[]; folder?: Folder } | null>(null);
	/** Where it would land: 'f:<folder>', 'v:<vault>', or 's:<session>:b|a' (before, after). */
	let over = $state<string | null>(null);

	function draggable(vault: VaultView): boolean {
		return fine && writable(vault) && (!!ondropsessions || !!ondropfolder);
	}

	function startSessions(event: DragEvent, s: Session, vault: VaultView) {
		const key = keyOf(vault, s);
		// A selected one takes the selection of its vault along.
		const list = selected.has(key) ? picked.filter((p) => p.vault.id === vault.id).map((p) => p.session) : [s];
		const order = shownOrder;
		list.sort((a, b) => order.indexOf(keyOf(vault, a)) - order.indexOf(keyOf(vault, b)));
		drag = { vault, sessions: list };
		event.dataTransfer?.setData('text/plain', list.map((x) => x.name).join('\n'));
		if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
	}

	function startFolder(event: DragEvent, folder: Folder, vault: VaultView) {
		drag = { vault, folder };
		event.dataTransfer?.setData('text/plain', folder.name);
		if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
	}

	function endDrag() {
		drag = null;
		over = null;
	}

	/** Can the dragged ones go into `folderId` (null: the top) of `vault`? */
	function takes(vault: VaultView, folderId: string | null): boolean {
		if (!drag || drag.vault.id !== vault.id) return false;
		if (drag.folder) return drag.folder.id !== folderId && (drag.folder.parent_id ?? null) !== folderId && canMoveFolder(vault.folders, drag.folder.id, folderId);
		return !!drag.sessions?.some((s) => (s.folderId ?? null) !== folderId);
	}

	function overFolder(event: DragEvent, vault: VaultView, folderId: string | null) {
		if (!takes(vault, folderId)) return;
		event.preventDefault();
		if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
		over = folderId ? `f:${folderId}` : `v:${vault.id}`;
	}

	function dropFolder(event: DragEvent, vault: VaultView, folderId: string | null) {
		event.preventDefault();
		const d = drag;
		endDrag();
		if (!d || !takes_(d, vault, folderId)) return;
		if (d.folder) ondropfolder?.(vault, d.folder, folderId);
		else if (d.sessions) ondropsessions?.(vault, d.sessions, folderId);
	}

	function takes_(d: NonNullable<typeof drag>, vault: VaultView, folderId: string | null): boolean {
		const was = drag;
		drag = d;
		const ok = takes(vault, folderId);
		drag = was;
		return ok;
	}

	/** Sessions dropped beside a session: into its folder at that place,
	 *  where the folder keeps its own order and no search is on. */
	function reorderable(vault: VaultView, folderId: string | null): boolean {
		if (!drag?.sessions || drag.vault.id !== vault.id) return false;
		return canReorder(folderSort(vault, folderId), sort, !!keep);
	}

	function overRow(event: DragEvent, s: Session, vault: VaultView, folderId: string | null) {
		if (!reorderable(vault, folderId)) return;
		event.preventDefault();
		event.stopPropagation();
		const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
		over = `s:${s.id}:${event.clientY < rect.top + rect.height / 2 ? 'b' : 'a'}`;
	}

	function dropRow(event: DragEvent, s: Session, vault: VaultView, folderId: string | null, siblings: Session[]) {
		event.preventDefault();
		event.stopPropagation();
		const d = drag;
		const where = over;
		endDrag();
		if (!d?.sessions || !where || !reorderable_(d, vault, folderId)) return;
		const ids = siblings.map((x) => x.id);
		const moving = d.sessions.map((x) => x.id);
		if (moving.length === 1 && moving[0] === s.id) return;
		const index = ids.indexOf(s.id) + (where.endsWith(':b') ? 0 : 1);
		ondropsessions?.(vault, d.sessions, folderId, placeAt(ids, moving, index));
	}

	function reorderable_(d: NonNullable<typeof drag>, vault: VaultView, folderId: string | null): boolean {
		const was = drag;
		drag = d;
		const ok = reorderable(vault, folderId);
		drag = was;
		return ok;
	}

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
		menuPage = 'main';
		menu = { x: Math.min(event.clientX, innerWidth - 220), y: Math.min(event.clientY, innerHeight - 340), target };
	}

	// A long press opens the menu on touch screens; iOS Safari sends no
	// contextmenu event for one.
	let press: { timer: ReturnType<typeof setTimeout>; x: number; y: number } | null = null;
	let pressed = false;
	/** When a long press opened the menu: the finger's release that follows
	 *  must not close it again. */
	let heldAt = 0;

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
				heldAt = Date.now();
				menuPage = 'main';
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
		vaults.map((vault) => ({ vault, tree: vault.error ? null : buildTree(vault.folders, vault.sessions, keep, sort, recentSessionIds()) }))
	);

	/** Sessions connected to lately in this browser, newest first. */
	const recents = $derived.by(() => {
		const out: Picked[] = [];
		for (const id of recentSessionIds()) {
			for (const vault of vaults) {
				const session = vault.error ? undefined : vault.sessions.find((s) => s.id === id);
				if (session && (!keep || keep(session))) {
					out.push({ vault, session });
					break;
				}
			}
		}
		return out;
	});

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

{#snippet row(s: Session, vault: VaultView, depth: number, siblings?: Session[], folderId: string | null = null)}
	{@const can = connectable.has(s.kind)}
	{@const markers = markersFor(styles, s.tags, vault.personal ? null : vault.id)}
	{@const key = keyOf(vault, s)}
	{@const picking = selecting && writable(vault)}
	{@const actionTitle = can
		? t(prefs.doubleClickToOpen ? 'session.double_click_connect_to' : 'session.connect_to', { name: s.name })
		: t('web.list_unavailable')}
	<div
		class="session row-btn"
		class:compact={prefs.compactLayout}
		role="button"
		tabindex="0"
		class:open={open.has(s.id)}
		class:current={current === s.id}
		class:unavailable={!can && !picking}
		class:selected={selected.has(key)}
		class:drop-before={over === `s:${s.id}:b`}
		class:drop-after={over === `s:${s.id}:a`}
		style:padding-left="{10 + depth * 14}px"
		title={prefs.compactLayout
			? [s.name, address(s), s.kind.toUpperCase(), s.tags.join(', '), actionTitle].filter(Boolean).join('\n')
			: can ? `${actionTitle}\n${address(s)}` : actionTitle}
		aria-disabled={!can && !picking}
		aria-pressed={picking ? selected.has(key) : undefined}
		draggable={siblings && draggable(vault) ? 'true' : undefined}
		ondragstart={(e) => startSessions(e, s, vault)}
		ondragend={endDrag}
		ondragover={(e) => siblings && overRow(e, s, vault, folderId)}
		ondrop={(e) => siblings && dropRow(e, s, vault, folderId, siblings)}
		onclick={(e) => rowClick(e, s, vault)}
		ondblclick={(e) => rowDouble(e, s, vault)}
		onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), rowClick(e as unknown as MouseEvent, s, vault))}
		oncontextmenu={(e) => openMenu(e, { vault, session: s })}
		onpointerdown={(e) => holdStart(e, { vault, session: s })}
		onpointermove={holdMove}
		onpointerup={holdEnd}
		onpointercancel={holdEnd}
	>
		{#if picking}
			<span class="check" aria-hidden="true">{selected.has(key) ? '☑' : '☐'}</span>
		{/if}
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
					{:else if s.kind === 'ftp' || s.kind === 's3' || s.raw?.files === 'sftp' || s.raw?.files === 'scp'}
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
			{#if !prefs.compactLayout}<span class="sub">{address(s)}</span>{/if}
		</span>
		{#if !prefs.compactLayout && s.kind !== 'ssh'}
			<span class="kind">{s.kind.toUpperCase()}</span>
		{/if}
	</div>
{/snippet}

{#snippet folder(node: Node, vault: VaultView, depth: number)}
	{@const id = `${vault.id}/${node.folder.id}`}
	<div
		class="folder row-btn"
		role="button"
		tabindex="0"
		class:drop-into={over === `f:${node.folder.id}`}
		style:padding-left="{6 + depth * 14}px"
		aria-expanded={isOpen(id)}
		draggable={draggable(vault) ? 'true' : undefined}
		ondragstart={(e) => startFolder(e, node.folder, vault)}
		ondragend={endDrag}
		ondragover={(e) => overFolder(e, vault, node.folder.id)}
		ondragleave={() => over === `f:${node.folder.id}` && (over = null)}
		ondrop={(e) => dropFolder(e, vault, node.folder.id)}
		onclick={() => !afterHold() && toggle(id)}
		onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), toggle(id))}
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
	</div>
	{#if isOpen(id)}
		{#each node.children as child (child.folder.id)}
			{@render folder(child, vault, depth + 1)}
		{/each}
		{#each node.sessions as s (s.id)}
			{@render row(s, vault, depth + 1, node.sessions, node.folder.id)}
		{/each}
	{/if}
{/snippet}

<div class="tree">
	<div class="toolbar">
		<input class="search" type="search" placeholder={t('web.search')} aria-label={t('web.search')} bind:value={search} />
		<select class="sort" title={t('session.sort_by')} aria-label={t('session.sort_by')} value={sort} onchange={(e) => setSort(e.currentTarget.value as ListSort)}>
			{#each LIST_SORTS as [key, label] (key)}<option value={key}>{t(label)}</option>{/each}
		</select>
		{#if onquick}
			<button class="tool" title={t('session.quick_connect')} aria-label={t('session.quick_connect')} onclick={onquick}>
				<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13 2 4 14h7l-1 8 9-12h-7z" /></svg>
			</button>
		{/if}
	</div>
	{#if onbulk && (selecting || selected.size > 0)}
		<div class="bulk-bar" role="toolbar" aria-label={t('session.selection')}>
			<span class="bulk-count">{t('session.selected_n', { count: String(picked.length) })}</span>
			<button class="small" onclick={selectAll}>{t('session.select_all')}</button>
			<button class="small" onclick={stopSelecting}>{t('session.done_selecting')}</button>
			<div class="bulk-actions">
				<button class="small" disabled={!picked.length} onclick={() => bulk('edit', picked)}>{t('bulk.edit')}</button>
				{#if oncompare}<button class="small" disabled={picked.length < 2} title={t('compare.hint')} onclick={() => oncompare(picked)}>{t('compare.action')}</button>{/if}
				{#if onrun}<button class="small" disabled={!picked.some((p) => isSsh(p.session))} onclick={() => onrun(picked.filter((p) => isSsh(p.session)), '')}>{t('tags.menu_run')}</button>{/if}
				<select
					class="small"
					aria-label={t('session.move_to_folder')}
					title={oneVault ? t('session.move_to_folder') : t('session.move_mixed_vaults')}
					disabled={!picked.length || !oneVault}
					value=""
					onchange={(e) => {
						const v = e.currentTarget.value;
						e.currentTarget.value = '';
						if (v) bulk('move', picked, v === '@top' ? null : v);
					}}
				>
					<option value="">{t('session.move_to_folder')}</option>
					<option value="@top">{t('web.edit_no_folder')}</option>
					{#each oneVault ? folderChoices(oneVault) : [] as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
				</select>
				<button class="small" disabled={!picked.length} onclick={() => bulk('vault', picked)}>{t('session.vault_move_menu')}</button>
				<button class="small danger" disabled={!picked.length} onclick={() => bulk('trash', picked)}>{t('web.edit_trash')}</button>
			</div>
		</div>
	{/if}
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
		{#if recents.length}
			{@const id = 'recent'}
			<button class="vault" aria-expanded={isOpen(id)} onclick={() => toggle(id)}>
				<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
				<span class="name">{t('start.recent')}</span>
			</button>
			{#if isOpen(id)}
				{#each recents as r (r.vault.id + r.session.id)}
					{@render row(r.session, r.vault, 0)}
				{/each}
			{/if}
		{/if}
		{#each shown as { vault, tree } (vault.id)}
			{@const id = `vault:${vault.id}`}
			<div class="vault-row">
				<button
					class="vault"
					class:drop-into={over === `v:${vault.id}`}
					aria-expanded={isOpen(id)}
					onclick={() => toggle(id)}
					oncontextmenu={(e) => openMenu(e, { vault })}
					ondragover={(e) => overFolder(e, vault, null)}
					ondragleave={() => over === `v:${vault.id}` && (over = null)}
					ondrop={(e) => dropFolder(e, vault, null)}
				>
					<svg class="chevron" class:turned={isOpen(id)} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
					<span class="name">{vaultLabel(vault)}</span>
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
						{@render row(s, vault, 0, tree.loose, null)}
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
	<div class="backdrop sheetable" onclick={() => Date.now() - heldAt > 600 && (menu = null)} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></div>
	<!-- A sheet from the bottom on phones (style.css), named by what it acts on. -->
	<div class="menu sheetable" role="menu" style:left="{menu.x}px" style:top="{menu.y}px">
		<div class="sheet-title">{target.session ? target.session.name : target.folder ? target.folder.name : vaultLabel(target.vault)}</div>
		{#if target.session && menuPage === 'tags'}
			<button role="menuitem" class="back" onclick={() => (menuPage = 'main')}>‹ {t('tags.page')}</button>
			{#each uniqueTags(target.session.tags) as tag (tag)}
				<hr />
				<div class="label">{tag}</div>
				<button role="menuitem" title={t('tags.open_all_tagged', { tag })} onclick={() => openTagged(tag)}>{t('tags.open')}</button>
				{#if onrun && tagged(tag, true).length}
					<button role="menuitem" title={t('tags.run_on_tagged', { tag })} onclick={() => runTagged(tag)}>{t('tags.menu_run')}</button>
				{/if}
			{/each}
		{:else if target.folder && menuPage === 'sort'}
			{@const f = target.folder}
			<button role="menuitem" class="back" onclick={() => (menuPage = 'main')}>‹ {t('folder.sort_sessions')}</button>
			{#each FOLDER_SORTS as [value, label] (value ?? 'list')}
				<button role="menuitem" class:current-choice={(f.session_sort ?? null) === value} onclick={() => setFolderSort(target.vault, f, value)}>{t(label)}</button>
			{/each}
			{#if f.session_sort !== 'name' && f.session_sort !== 'host'}
				<hr />
				<button role="menuitem" disabled={!inside(target.vault, f.id).length} onclick={() => sortFolderByName(target.vault, f)}>{t('folder.sort_by_name')}</button>
			{/if}
		{:else if target.session}
			{#if connectable.has(target.session.kind)}
				<button role="menuitem" onclick={() => act('connect')}>{t('web.connect')}</button>
			{/if}
			{#if canWrite}
				{@const many = pickedFor(target)}
				{#if many.length > 1}
					<button role="menuitem" onclick={() => bulk('edit', many)}>{t('bulk.edit_n', { count: String(many.length) })}</button>
					{#if oncompare}<button role="menuitem" title={t('compare.hint')} onclick={() => { oncompare(many); menu = null; }}>{t('compare.action_n', { count: String(many.length) })}</button>{/if}
					{#if onrun && many.some((p) => isSsh(p.session))}<button role="menuitem" onclick={() => { onrun(many.filter((p) => isSsh(p.session)), ''); menu = null; }}>{t('tags.menu_run')}</button>{/if}
					<button role="menuitem" onclick={() => bulk('vault', many)}>{t('session.vault_move_menu')}</button>
					<button role="menuitem" class="danger" onclick={() => bulk('trash', many)}>{t('web.edit_trash')} ({many.length})</button>
				{:else}
					<button role="menuitem" onclick={() => act('edit')}>{t('web.edit_session')}</button>
					<button role="menuitem" onclick={() => act('duplicate')}>{t('session.clone')}</button>
					{#if steppable(target.vault, target.session)}
						{@const sib = siblingsOf(target.vault, target.session)}
						{@const at = sib.findIndex((x) => x.id === target.session!.id)}
						<button role="menuitem" disabled={at <= 0} onclick={() => moveStep(target, -1)}>{t('session.move_up')}</button>
						<button role="menuitem" disabled={at < 0 || at >= sib.length - 1} onclick={() => moveStep(target, 1)}>{t('session.move_down')}</button>
					{/if}
					{#if onbulk}<button role="menuitem" onclick={() => bulk('vault', many)}>{t('session.vault_move_menu')}</button>{/if}
					{#if onbulk}
						<button role="menuitem" onclick={() => { const k = keyOf(target.vault, target.session!); menu = null; selecting = true; selected = new Set([k]); anchor = k; }}>{t('session.select_sessions')}</button>
					{/if}
					<button role="menuitem" class="danger" onclick={() => act('trash')}>{t('web.edit_trash')}</button>
				{/if}
			{/if}
			{#if onopenall && uniqueTags(target.session.tags).length}
				<button role="menuitem" onclick={() => (menuPage = 'tags')}>{t('tags.page')} ›</button>
			{/if}
		{:else}
			{#if canWrite}
				<button role="menuitem" onclick={() => act('new-session')}>{t('web.edit_new_session')}</button>
				<button role="menuitem" onclick={() => act('new-folder')}>{t('web.edit_new_folder')}</button>
			{/if}
			{#if target.folder && onopenall}
				{@const openable = openableInside(target.vault, target.folder.id)}
				{@const fname = target.folder.name}
				<button role="menuitem" disabled={!openable.length} onclick={() => { onopenall(openable, { folder: fname }); menu = null; }}>{t('folder.open_all', { count: String(openable.length) })}</button>
			{/if}
			{#if target.folder && canWrite}
				<button role="menuitem" onclick={() => act('rename')}>{t('web.edit_folder_menu')}</button>
				{#if onorder}
					<button role="menuitem" onclick={() => (menuPage = 'sort')}>{t('folder.sort_sessions')} ›</button>
				{/if}
				{#if onbulk}
					{@const all = inside(target.vault, target.folder.id)}
					<button role="menuitem" disabled={!all.length} onclick={() => { const v = target.vault; menu = null; selecting = true; selected = new Set(all.map((x) => keyOf(v, x))); }}>{t('bulk.select_folder')}</button>
					<button role="menuitem" disabled={!all.length} onclick={() => bulk('edit', all.map((session) => ({ vault: target.vault, session })))}>{t('folder.edit_inside')}</button>
				{/if}
				{#if folderEmpty(target.vault, target.folder.id)}
					<button role="menuitem" class="danger" onclick={() => act('delete-folder')}>{t('web.edit_delete_folder')}</button>
				{/if}
			{/if}
			{#if !target.folder}
				{#if canWrite && onbulk}
					<button role="menuitem" onclick={() => { menu = null; selecting = true; }}>{t('session.select_sessions')}</button>
				{/if}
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
	.menu button:disabled {
		opacity: 0.5;
		cursor: default;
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
	.toolbar {
		container-type: inline-size;
		flex-wrap: wrap;
		display: flex;
		gap: 4px;
		margin: 0 0 8px;
		align-items: center;
	}
	.search {
		flex: 1;
		min-width: 0;
		margin: 0;
	}
	.sort {
		width: auto;
		max-width: 120px;
		font-size: 12px;
	}
	.toolbar > * {
		min-height: 32px;
	}
	.toolbar .tool {
		width: auto;
		display: grid;
		place-items: center;
		min-width: 32px;
		background: transparent;
		border-color: transparent;
		flex-shrink: 0;
		padding: 5px 7px;
		color: var(--text-2);
	}
	@container (max-width: 380px) {
		.search {
			flex-basis: 100%;
		}
		.sort {
			flex: 1;
			max-width: none;
			font-size: 13px;
		}
	}
	.search::placeholder {
		color: var(--text-2);
		opacity: 1;
	}
	.toolbar .tool:hover {
		color: inherit;
	}
	.menu .label {
		padding: 4px 10px 2px;
		font-size: 11px;
		font-weight: 600;
		color: var(--text-2);
	}
	.menu .back {
		font-weight: 600;
	}
	.menu .current-choice::after {
		content: ' ✓';
		color: var(--accent);
	}
	.list {
		overflow-y: auto;
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	button,
	.row-btn {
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
	button:hover,
	.row-btn:hover {
		background: var(--bg-3);
	}
	.row-btn {
		cursor: pointer;
		user-select: none;
		box-sizing: border-box;
	}
	.row-btn:focus-visible,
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
	.session:focus:not(.current):not(.selected) {
		background: color-mix(in srgb, var(--accent) 14%, transparent);
	}
	.session.compact {
		padding-block: 2px;
		min-height: 24px;
	}
	@media (pointer: coarse) {
		.session.compact,
		.row-btn,
		.toolbar > * {
			min-height: 44px;
		}
		.sort {
			font-size: 16px;
		}
		.toolbar .tool {
			min-width: 44px;
		}
	}
	.session.open {
		background: color-mix(in srgb, var(--accent) 10%, transparent);
	}
	.session.current {
		background: var(--color-accent-subtle);
		box-shadow: inset 3px 0 var(--accent);
	}
	.session.selected {
		background: color-mix(in srgb, var(--accent) 30%, transparent);
	}
	.drop-into {
		outline: 2px dashed var(--accent);
		outline-offset: -2px;
	}
	.drop-before {
		box-shadow: inset 0 2px 0 var(--accent);
	}
	.drop-after {
		box-shadow: inset 0 -2px 0 var(--accent);
	}
	.check {
		flex-shrink: 0;
		width: 14px;
		color: var(--accent);
	}
	.bulk-bar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
		padding: 6px;
		margin-bottom: 6px;
		border: 1px solid var(--border);
		border-radius: 8px;
		background: var(--bg-2);
	}
	.bulk-count {
		flex: 1;
		font-size: 12px;
		font-weight: 600;
	}
	.bulk-bar button.small {
		width: auto;
		border: 1px solid var(--border);
		padding: 3px 8px;
		font-size: 12px;
	}
	.bulk-actions {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		width: 100%;
	}
	.bulk-bar select.small {
		font-size: 12px;
		padding: 3px 4px;
		max-width: 150px;
	}
	.bulk-bar .danger {
		color: var(--danger);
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
