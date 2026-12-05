<script lang="ts">
	/**
	 * The DevOps workspaces in the Sessions list, under the sessions: each
	 * switched-on tool, with what it holds beneath it. Kubernetes clusters and
	 * container hosts open a tab each; database connections open in the
	 * Databases tab, which has its own tabs for queries and tables; Ansible and
	 * OpenTofu projects open in their workspace's tab. They used to be pages
	 * picked from the start of the tab bar (see #lib/state/navigation).
	 */
	import { getEnabledDevopsTools, type DevopsTool, type DevopsToolId } from '#lib/state/devops.svelte.js';
	import { openDevopsTab, tabTarget } from '#lib/state/navigation.svelte.js';
	import { closeTab, getActiveTab, getTabs } from '#lib/state/tabs.svelte.js';
	import { clustersChanged, getClustersVersion } from '#lib/state/k8s.svelte.js';
	import { getHostsVersion, hostsChanged } from '#lib/state/containers.svelte.js';
	import { k8sClusters } from '#lib/ipc/k8s.js';
	import { ctrHostDelete, ctrHostSetTags, ctrHosts, type ContainerHost, type Environment } from '#lib/ipc/containers.js';
	import type { DbConnectionView } from '#lib/ipc/db.js';
	import * as dbState from '#lib/state/db.svelte.js';
	import * as ansible from '#lib/state/ansible.svelte.js';
	import * as tofu from '#lib/state/tofu.svelte.js';
	import { vaultState } from '#lib/state/vault.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { ask } from '#lib/state/ask.svelte.js';
	import { longPress } from '#lib/utils/longPress.js';
	import DbMenu, { type MenuItem } from '#lib/components/db/DbMenu.svelte';
	import ConnectionEditor from '#lib/components/db/ConnectionEditor.svelte';
	import HostEditor from '#lib/components/containers/HostEditor.svelte';
	import AnsibleProjectEditor from '#lib/components/ansible/AnsibleProjectEditor.svelte';
	import EnvBadge from '#lib/components/devops/EnvBadge.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import TagMarkers from '#lib/components/tags/TagMarkers.svelte';
	import TagsDialog from '#lib/components/tags/TagsDialog.svelte';
	import { hasTag, matchesTagQuery, parseTagQuery, removeFrom, renameIn } from '#lib/sessions/tags.js';
	import { reportTags } from '#lib/state/tags.svelte.js';
	import { registerTagHandler } from '#lib/state/tag-actions.js';
	import { k8sClusterSetTags } from '#lib/ipc/k8s.js';
	import { dbSetConnectionTags } from '#lib/ipc/db.js';
	import { ansibleSetProjectTags } from '#lib/ipc/ansible.js';
	import { tofuSetProjectTags } from '#lib/ipc/tofu.js';

	interface Props {
		/** The Sessions list's search: rows that do not match it are hidden. */
		search?: string;
		/** The Sessions list's tag filter (View menu): items with any of them. */
		filterTags?: string[];
	}

	let { search = '', filterTags = [] }: Props = $props();

	/** One thing a tool holds: a cluster, a host, a connection, a project. */
	interface Item {
		id: string;
		name: string;
		environment?: Environment;
		tags: string[];
		/** Open somewhere now, and that tab in front. */
		open: boolean;
		current: boolean;
	}

	const STORAGE_KEY = 'reach.sessions.devops';

	/** Folded: the group ('group') and each tool's list (its id). */
	function readFolded(): Record<string, boolean> {
		try {
			const raw = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}');
			return raw && typeof raw === 'object' ? raw : {};
		} catch {
			return {};
		}
	}

	let folded = $state<Record<string, boolean>>(readFolded());

	function isFolded(key: string): boolean {
		return query === '' && !!folded[key];
	}

	function fold(key: string): void {
		folded[key] = !isFolded(key);
		try {
			localStorage.setItem(STORAGE_KEY, JSON.stringify(folded));
		} catch {
			// Not remembered then.
		}
	}

	let tools = $derived(getEnabledDevopsTools());
	let on = $derived(new Set(tools.map((d) => d.id)));

	// ---- What each tool holds ----------------------------------------------

	let clusters = $state<{ id: string; name: string; environment: Environment; tags: string[] }[]>([]);
	$effect(() => {
		void getClustersVersion();
		if (!on.has('kubernetes')) {
			clusters = [];
			return;
		}
		k8sClusters()
			.then((list) => (clusters = (list ?? []).map((c) => ({ id: c.id, name: c.name, environment: c.environment, tags: c.tags ?? [] }))))
			.catch(() => (clusters = []));
	});

	let hosts = $state<ContainerHost[]>([]);
	$effect(() => {
		void getHostsVersion();
		if (!on.has('containers')) {
			hosts = [];
			return;
		}
		let cancelled = false;
		ctrHosts()
			.then((list) => { if (!cancelled) hosts = list ?? []; })
			.catch(() => { if (!cancelled) hosts = []; });
		return () => { cancelled = true; };
	});

	$effect(() => {
		if (on.has('databases') && !dbState.isLoaded()) void dbState.loadConnections();
	});

	// Projects live in the vault: read once it is open, again for another user.
	$effect(() => {
		if (vaultState.locked) return;
		void vaultState.userUuid;
		if (on.has('ansible')) void ansible.loadProjects();
		if (on.has('tofu')) void tofu.loadProjects();
	});

	let tabs = $derived(getTabs());
	let active = $derived(getActiveTab());

	function tabsOf(tool: DevopsToolId) {
		return tabs.filter((x) => x.type === 'devops' && x.devopsTool === tool);
	}

	function itemsOf(tool: DevopsToolId): Item[] {
		const mine = tabsOf(tool);
		const inFront = mine.some((x) => x.id === active?.id);
		const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
		switch (tool) {
			case 'kubernetes':
			case 'containers':
				return [...(tool === 'kubernetes' ? clusters : hosts)].sort(byName).map((x) => {
					const its = mine.filter((tab) => tabTarget(tab) === x.id);
					return { id: x.id, name: x.name, environment: x.environment, tags: x.tags ?? [], open: its.length > 0, current: its.some((tab) => tab.id === active?.id) };
				});
			case 'databases':
				return [...(dbState.getConnections() ?? [])].sort(byName).map((c) => ({
					id: c.id,
					name: c.name,
					tags: c.tags ?? [],
					environment: c.production ? 'production' as const : undefined,
					open: !!dbState.getOpen(c.id),
					current: inFront && !!dbState.getOpen(c.id)
				}));
			case 'ansible':
			case 'tofu': {
				const st = tool === 'ansible' ? ansible : tofu;
				const shown = st.getActiveProjectId();
				return [...(st.getProjects() ?? [])].sort(byName).map((p) => ({
					id: p.id,
					name: p.name,
					tags: p.tags ?? [],
					open: mine.length > 0 && p.id === shown,
					current: inFront && p.id === shown
				}));
			}
		}
	}

	// ---- Opening ---------------------------------------------------------------

	async function openItem(tool: DevopsToolId, item: { id: string; name: string }): Promise<void> {
		switch (tool) {
			case 'kubernetes':
			case 'containers':
				openDevopsTab(tool, item.id, item.name);
				return;
			case 'databases':
				return openDatabase(item.id);
			case 'ansible':
			case 'tofu': {
				const st = tool === 'ansible' ? ansible : tofu;
				openDevopsTab(tool);
				if (st.getActiveProjectId() === item.id) return;
				// A run goes on in its project; switching would hide it.
				if (st.isCommandRunning()) {
					addToast(t('devops.project_busy'), 'warning');
					return;
				}
				try {
					await st.openProject(item.id);
				} catch (e) {
					addToast(String(e), 'error');
				}
				return;
			}
		}
	}

	async function openDatabase(id: string): Promise<void> {
		openDevopsTab('databases');
		if (dbState.isConnecting(id)) return;
		const info = dbState.getOpen(id) ?? await dbState.openConnection(id);
		if (info?.engine === 'redis') dbState.openRedis(id);
	}

	/** A tool's own row: its tab (a Kubernetes or Containers tab at its picker). */
	function openTool(tool: DevopsTool): void {
		if (tool.id === 'kubernetes' || tool.id === 'containers') {
			const picker = tabsOf(tool.id).find((x) => !tabTarget(x));
			if (picker || tabsOf(tool.id).length === 0) {
				openDevopsTab(tool.id);
				return;
			}
		}
		openDevopsTab(tool.page);
	}

	function toolState(tool: DevopsTool): { open: boolean; current: boolean } {
		const mine = tabsOf(tool.id);
		return { open: mine.length > 0, current: mine.some((x) => x.id === active?.id) };
	}

	// ---- Context menus ----------------------------------------------------------

	const createLabels = {
		databases: 'db.new_connection',
		containers: 'ctr.add_host',
		ansible: 'ansible.new_project'
	} as const;
	type MenuTool = keyof typeof createLabels;

	function hasMenu(id: DevopsToolId): id is MenuTool {
		return Object.hasOwn(createLabels, id);
	}

	type Editor =
		| { tool: 'databases'; connection: DbConnectionView | null }
		| { tool: 'containers'; host: ContainerHost | null }
		| { tool: 'ansible' };

	let editor = $state<Editor | null>(null);
	let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);

	function showMenu(e: MouseEvent, items: MenuItem[]): void {
		e.preventDefault();
		e.stopPropagation();
		menu = { x: e.clientX, y: e.clientY, items };
	}

	/**
	 * A tool's row is a folder: a click folds or unfolds what it holds, as a
	 * session folder does. With nothing beneath it there is nothing to fold, so
	 * the click opens the tool's tab (where its first item is added).
	 */
	function toolClick(tool: DevopsTool, count: number): void {
		if (count > 0) fold(tool.id);
		else openTool(tool);
	}

	function toolMenu(e: MouseEvent, tool: DevopsTool): void {
		const id = tool.id;
		const items: MenuItem[] = [{ label: t('devops.open_item', { name: tool.label() }), action: () => openTool(tool) }];
		if (hasMenu(id)) items.push({ label: t(createLabels[id]), action: () => {
			if (id === 'databases') editor = { tool: id, connection: null };
			else if (id === 'containers') editor = { tool: id, host: null };
			else editor = { tool: id };
		} });
		showMenu(e, items);
	}

	function closeHostTab(id: string): void {
		const tab = tabsOf('containers').find((tab) => tabTarget(tab) === id);
		if (tab) closeTab(tab.id);
	}

	function hostSaved(host: ContainerHost, previous: ContainerHost | null): void {
		hostsChanged();
		if (!previous) {
			openDevopsTab('containers', host.id, host.name);
			return;
		}
		// An existing connection still uses the previous route, engine and access mode.
		if (host.engine !== previous.engine || host.readOnly !== previous.readOnly ||
			host.route.kind !== previous.route.kind ||
			(host.route.kind === 'session' && previous.route.kind === 'session' && host.route.sessionId !== previous.route.sessionId)) {
			closeHostTab(host.id);
		}
	}

	function hostDeleted(id: string): void {
		closeHostTab(id);
		hostsChanged();
	}

	async function removeHost(host: ContainerHost): Promise<void> {
		const label = t('ctr.remove_host');
		if (!await ask(`${label} “${host.name}”?\n${t('ctr.remove_host_sure')}`, { confirmLabel: label })) return;
		try {
			await ctrHostDelete(host.id);
			hostDeleted(host.id);
		} catch (e) {
			addToast(String(e), 'error');
		}
	}

	function busyProject(id: string): boolean {
		return ansible.getActiveProjectId() === id && ansible.isCommandRunning();
	}

	async function removeProject(item: Item): Promise<void> {
		const label = t('ansible.delete');
		if (!await ask(`${item.name}\n${t('ansible.delete_confirm')}`, { confirmLabel: label })) return;
		if (busyProject(item.id)) {
			addToast(t('devops.project_busy'), 'warning');
			return;
		}
		try {
			await ansible.deleteProject(item.id);
		} catch (e) {
			addToast(String(e), 'error');
		}
	}

	function itemMenu(e: MouseEvent, tool: DevopsTool, item: Item): void {
		const openItemAction = () => void openItem(tool.id, item);
		const label = t('devops.open_item', { name: item.name });
		switch (tool.id) {
			case 'databases': {
				const connection = dbState.getConnection(item.id);
				if (!connection) return;
				const open = dbState.getOpen(item.id);
				const connecting = dbState.isConnecting(item.id);
				const items: MenuItem[] = [
					{ label: open ? label : t('db.connect'), disabled: connecting, action: openItemAction }
				];
				if (open || connecting) items.push({ label: t(connecting ? 'common.cancel' : 'db.disconnect'), action: () => void dbState.closeConnection(item.id) });
				showMenu(e, [
					...items,
					{ separator: true, label: '' },
					{ label: t('db.edit_connection'), disabled: connecting, action: () => (editor = { tool: 'databases', connection }) },
					tagsItem(tool.id, item),
					{ label: t('db.delete_connection'), disabled: connecting, danger: true, action: () => void dbState.confirmRemove(connection) }
				]);
				return;
			}
			case 'containers': {
				const host = hosts.find((host) => host.id === item.id);
				if (!host) return;
				const items: MenuItem[] = [{ label, action: openItemAction }];
				if (item.open) items.push({ label: t('shortcuts.tab_close'), action: () => closeHostTab(item.id) });
				showMenu(e, [
					...items,
					{ separator: true, label: '' },
					{ label: t('ctr.edit_host'), action: () => (editor = { tool: 'containers', host }) },
					tagsItem(tool.id, item),
					{ label: t('ctr.remove_host'), danger: true, action: () => void removeHost(host) }
				]);
				return;
			}
			case 'ansible': {
				const items: MenuItem[] = [{ label, action: openItemAction }];
				const busy = busyProject(item.id);
				if (item.open) items.push({
					label: t('ansible.back_to_projects'),
					disabled: busy,
					action: () => {
						if (ansible.getActiveProjectId() === item.id && !busyProject(item.id)) ansible.closeProject();
					}
				});
				showMenu(e, [
					...items,
					{ separator: true, label: '' },
					tagsItem(tool.id, item),
					{ label: t('ansible.delete'), disabled: busy, danger: true, action: () => void removeProject(item) }
				]);
				return;
			}
			case 'kubernetes':
			case 'tofu':
				showMenu(e, [{ label, action: openItemAction }, { separator: true, label: '' }, tagsItem(tool.id, item)]);
		}
	}

	// ---- Tags ----------------------------------------------------------------------

	let tagging = $state<{ tool: DevopsToolId; item: Item } | null>(null);

	function tagsItem(tool: DevopsToolId, item: Item): MenuItem {
		return { label: t('tags.edit'), action: () => (tagging = { tool, item }) };
	}

	async function saveTags(tool: DevopsToolId, id: string, tags: string[]): Promise<void> {
		switch (tool) {
			case 'kubernetes':
				await k8sClusterSetTags(id, tags);
				clustersChanged();
				return;
			case 'containers':
				await ctrHostSetTags(id, tags);
				hostsChanged();
				return;
			case 'databases':
				await dbSetConnectionTags(id, tags);
				await dbState.loadConnections();
				return;
			case 'ansible':
				await ansibleSetProjectTags(id, tags);
				await ansible.loadProjects();
				return;
			case 'tofu':
				await tofuSetProjectTags(id, tags);
				await tofu.loadProjects();
		}
	}

	async function saveTagging(tags: string[]): Promise<void> {
		if (!tagging) return;
		try {
			await saveTags(tagging.tool, tagging.item.id, tags);
			tagging = null;
		} catch (e) {
			addToast(String(e), 'error');
		}
	}

	// Rename or remove a tag everywhere (Settings > Tags) reaches these too.
	registerTagHandler('devops', async (from, to) => {
		let changed = 0;
		let failed = 0;
		for (const tool of tools) {
			for (const item of itemsOf(tool.id)) {
				if (!hasTag(item.tags, from)) continue;
				try {
					await saveTags(tool.id, item.id, to ? renameIn(item.tags, from, to) : removeFrom(item.tags, from));
					changed++;
				} catch {
					failed++;
				}
			}
		}
		return { changed, failed };
	});

	$effect(() => reportTags('devops', tools.flatMap((tool) => itemsOf(tool.id).map((i) => i.tags))));

	// ---- Search ------------------------------------------------------------------

	let query = $derived(search.trim().toLowerCase());
	/** tag:x and -tag:x terms, and the text left over. */
	let tagQuery = $derived(parseTagQuery(search));
	let text = $derived(tagQuery.text.toLowerCase());
	let byTags = $derived(tagQuery.include.length > 0 || tagQuery.exclude.length > 0 || filterTags.length > 0);
	function matches(value: string): boolean {
		return !text || value.toLowerCase().includes(text);
	}

	function itemMatches(i: Item): boolean {
		if (filterTags.length && !filterTags.some((tag) => hasTag(i.tags, tag))) return false;
		if (!matchesTagQuery(tagQuery, i.tags)) return false;
		// The environment is found by name too (production, staging…).
		return matches(i.name) || (!!i.environment && i.environment !== 'none' && matches(i.environment)) || (!!text && i.tags.some((tag) => matches(tag)));
	}

	let rows = $derived(
		tools
			.map((tool) => {
				const all = itemsOf(tool.id);
				// The tool's own name shows all it holds, unless tags narrow it.
				const toolMatches = !byTags && matches(tool.label());
				const items = toolMatches ? all : all.filter(itemMatches);
				return { tool, all, items, shown: toolMatches || items.length > 0 };
			})
			.filter((r) => r.shown)
	);
</script>

{#if rows.length > 0}
	<div class="devops-group" role="group" aria-label={t('devops.sessions_group')}>
		<button class="group-header" onclick={() => fold('group')} aria-expanded={!isFolded('group')}>
			<svg width="10" height="10" viewBox="0 0 10 10" fill="none" class="chevron" class:collapsed={isFolded('group')} aria-hidden="true"><path d="M3 2l4 3-4 3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" /></svg>
			<span class="group-name">{t('devops.sessions_group')}</span>
			<span class="group-count">{rows.length}</span>
		</button>
		{#if !isFolded('group')}
			{#each rows as { tool, all, items } (tool.id)}
				{@const st = toolState(tool)}
				<button class="row tool" data-tool={tool.id} class:open={st.open} class:current={st.current} onclick={() => toolClick(tool, all.length)} oncontextmenu={(e) => toolMenu(e, tool)} use:longPress title={all.length > 0 ? t('devops.items_toggle', { name: tool.label() }) : tool.description()} aria-expanded={all.length > 0 ? !isFolded(tool.id) : undefined}>
					{#if all.length > 0}
						<svg width="10" height="10" viewBox="0 0 10 10" fill="none" class="chevron" class:collapsed={isFolded(tool.id)} aria-hidden="true"><path d="M3 2l4 3-4 3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" /></svg>
					{:else}
						<span class="chevron-space" aria-hidden="true"></span>
					{/if}
					<svg class="row-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true">
						<path d={tool.icon} stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
					</svg>
					<span class="row-name">{tool.label()}</span>
					{#if all.length > 0}<span class="group-count">{all.length}</span>{/if}
				</button>
				{#if !isFolded(tool.id)}
					{#each items as item (item.id)}
						<button class="row item" data-tool={tool.id} class:open={item.open} class:current={item.current} onclick={() => void openItem(tool.id, item)} oncontextmenu={(e) => itemMenu(e, tool, item)} use:longPress title={t('devops.open_item', { name: item.name })}>
							<span class="dot" class:on={item.open} aria-hidden="true"></span>
							<span class="row-name">{item.name}</span>
							<TagMarkers tags={item.tags} />
							{#if item.environment && tool.id !== 'databases'}<EnvBadge environment={item.environment} />{/if}
						</button>
					{/each}
				{/if}
			{/each}
		{/if}
	</div>
{/if}

{#if menu}
	<DbMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}

{#if tagging}
	<TagsDialog open name={tagging.item.name} tags={tagging.item.tags} onclose={() => (tagging = null)} onsave={saveTagging} />
{/if}

{#if editor?.tool === 'databases'}
	{@const isNew = !editor.connection}
	<ConnectionEditor open initial={editor.connection} onclose={() => (editor = null)} onsaved={(c) => { if (isNew) void openDatabase(c.id); }} />
{:else if editor?.tool === 'containers'}
	{@const previous = editor.host}
	<HostEditor open host={previous} onclose={() => (editor = null)} onsaved={(host) => hostSaved(host, previous)} ondeleted={hostDeleted} />
{:else if editor?.tool === 'ansible'}
	<AnsibleProjectEditor open onclose={() => (editor = null)} oncreate={(project) => {
		editor = null;
		void openItem('ansible', project);
	}} />
{/if}

<style>
	.devops-group {
		margin-top: 6px;
		padding-top: 4px;
		border-top: 1px solid var(--color-border);
	}

	.group-header {
		display: flex;
		align-items: center;
		gap: 5px;
		border: none;
		border-radius: 4px;
		background: transparent;
		color: var(--color-text-secondary);
		font-family: var(--font-sans);
		font-size: var(--text-sm);
		cursor: pointer;
	}

	.group-header {
		width: 100%;
		padding: 7px 10px;
	}

	.group-header:hover {
		background-color: var(--color-surface-hover);
	}

	.chevron {
		transition: transform 0.15s ease;
		transform: rotate(90deg);
	}

	.chevron.collapsed {
		transform: rotate(0deg);
	}

	.group-name {
		font-weight: 500;
		color: var(--color-text-primary);
	}

	.group-count {
		font-size: var(--text-2xs);
		opacity: 0.6;
	}

	.row {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 8px 6px 20px;
		border: none;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: var(--text-sm);
		text-align: left;
		cursor: pointer;
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.row.tool {
		gap: 6px;
		padding-left: 14px;
	}

	.row.tool .chevron,
	.chevron-space {
		flex-shrink: 0;
		width: 10px;
		color: var(--color-text-secondary);
	}

	.row.tool .group-count {
		margin-left: auto;
		color: var(--color-text-secondary);
	}

	.row.item {
		padding-left: 40px;
	}

	.row:hover {
		background-color: var(--color-surface-hover);
	}

	/* Open in a tab: tinted, as an open session is; the one in front more. */
	.row.open {
		background-color: color-mix(in srgb, var(--color-accent) 8%, transparent);
	}

	.row.current {
		background-color: color-mix(in srgb, var(--color-accent) 16%, transparent);
	}

	.row-icon {
		flex-shrink: 0;
		color: var(--color-text-secondary);
	}

	.row-name {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		flex-shrink: 0;
		background: var(--color-border);
	}

	.dot.on {
		background: var(--color-success, #3fb950);
	}

	@media (pointer: coarse) {
		.row {
			padding-top: 10px;
			padding-bottom: 10px;
		}
	}
</style>
