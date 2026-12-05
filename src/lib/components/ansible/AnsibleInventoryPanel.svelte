<!--
	The inventory editor. It edits the project's own inventory files, INI or
	YAML, so what Ansible runs with, what git holds and what is shown here
	are one thing. Two views of the same file: the editor (hosts, groups,
	variables) and the text itself. The editor rewrites the file when it
	saves; the text view keeps it exactly as typed, comments included.
-->
<script lang="ts">
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getActiveProject,
		getProjectFiles,
		refreshFiles,
		clearLegacyInventory,
		setInventoryDirty,
		refreshSync
	} from '#lib/state/ansible.svelte.js';
	import { ansibleReadFile, ansibleWriteFile } from '#lib/ipc/ansible.js';
	import Button from '#lib/components/shared/Button.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import { sessionList, sessionListFolders, type SessionConfig } from '#lib/ipc/sessions.js';
	import { pickerMatches, pickerOrder } from '#lib/sessions/folder-tree.js';
	import { SEARCH_MIN } from '#lib/utils/selectMenu.js';
	import { vaultState } from '#lib/state/vault.svelte.js';
	import { addSessions, alreadyInInventory } from '#lib/ansible/from-sessions.js';
	import { countTags, hasTag } from '#lib/sessions/tags.js';
	import { isInventoryFile } from '#lib/ansible/files.js';
	import {
		type Inventory,
		type InventoryFormat,
		type InventoryProblem,
		emptyInventory,
		formatOf,
		parseInventory,
		writeInventory,
		validate,
		groupsOfHost,
		setHostGroups,
		renameHost,
		renameGroup,
		removeHost as dropHost,
		removeGroup as dropGroup,
		findGroup,
		hasComments,
		mergeLegacy
	} from '#lib/ansible/inventory.js';

	let project = $derived(getActiveProject());
	let files = $derived(getProjectFiles());
	let inventoryFiles = $derived(files.filter(isInventoryFile));

	// ---- The open file ----------------------------------------------------
	let file = $state<string | null>(null);
	let format = $state<InventoryFormat>('ini');
	/** The file as it is on disk. */
	let original = $state('');
	/** The editor's model as it was read, written out: what "unchanged" means. */
	let originalModelText = $state('');
	let inv = $state<Inventory>(emptyInventory());
	let text = $state('');
	let mode = $state<'editor' | 'text'>('editor');
	let loading = $state(false);
	let saving = $state(false);
	let error = $state<string | null>(null);
	let parseError = $state<string | null>(null);
	/** Hosts from an earlier version were added; clear them once saved. */
	let legacyMerged = $state(false);

	let modelText = $derived(writeInventory(inv, format));
	let modelChanged = $derived(modelText !== originalModelText);
	let dirty = $derived(mode === 'text' ? text !== original : modelChanged);
	let problems = $derived<InventoryProblem[]>(mode === 'editor' ? validate(inv) : []);
	let commentsWillGo = $derived(mode === 'editor' && modelChanged && hasComments(original));
	let legacyCount = $derived((project?.inventoryHosts?.length ?? 0) + (project?.inventoryGroups?.length ?? 0));

	$effect(() => setInventoryDirty(dirty));
	$effect(() => () => setInventoryDirty(false));

	// Open the first inventory once the file list is known.
	$effect(() => {
		if (file === null && inventoryFiles.length > 0 && !loading) void openFile(inventoryFiles[0]);
	});

	async function openFile(path: string) {
		if (!project) return;
		loading = true;
		error = null;
		try {
			const content = await ansibleReadFile(project.id, path);
			load(path, content);
		} catch (e) {
			error = String(e);
		} finally {
			loading = false;
		}
	}

	function load(path: string, content: string) {
		file = path;
		format = formatOf(path);
		original = content;
		text = content;
		legacyMerged = false;
		editing = null;
		try {
			const parsed = parseInventory(content, format);
			inv = parsed;
			originalModelText = writeInventory(parsed, format);
			parseError = null;
		} catch (e) {
			inv = emptyInventory();
			originalModelText = writeInventory(inv, format);
			parseError = String((e as Error)?.message ?? e);
			mode = 'text';
		}
	}

	function pickFile(path: string) {
		if (path === file) return;
		if (dirty) {
			pendingFile = path;
			return;
		}
		void openFile(path);
	}

	let pendingFile = $state<string | null>(null);

	function setMode(next: 'editor' | 'text') {
		if (next === mode) return;
		if (next === 'text') {
			// Keep the file as typed unless the editor changed something.
			text = modelChanged ? modelText : original;
			mode = 'text';
			return;
		}
		try {
			inv = parseInventory(text, format);
			parseError = null;
			mode = 'editor';
		} catch (e) {
			parseError = String((e as Error)?.message ?? e);
		}
	}

	function revert() {
		if (file) load(file, original);
		if (!parseError) mode = 'editor';
	}

	async function save() {
		if (!project || !file || !dirty || saving) return;
		if (problems.length > 0) return;
		saving = true;
		error = null;
		const content = mode === 'text' ? text : modelText;
		try {
			await ansibleWriteFile(project.id, file, content);
			if (legacyMerged) await clearLegacyInventory();
			void refreshSync();
			const keepMode = mode;
			load(file, content);
			if (!parseError) mode = keepMode;
		} catch (e) {
			error = String(e);
		} finally {
			saving = false;
		}
	}

	// ---- New file ---------------------------------------------------------
	let showNew = $state(false);
	let newName = $state('inventory.ini');
	let newError = $derived.by(() => {
		const n = newName.trim();
		if (!n) return null;
		if (n.startsWith('/') || n.split('/').includes('..')) return t('ansible.inv_new_bad_path');
		if (files.includes(n)) return t('ansible.inv_new_exists');
		if (!isInventoryFile(n)) return t('ansible.inv_new_not_inventory');
		return null;
	});

	function openNew() {
		newName = inventoryFiles.includes('inventory.ini') ? 'inventories/production/hosts.yml' : 'inventory.ini';
		showNew = true;
	}

	async function createNew() {
		if (!project || newError || !newName.trim()) return;
		const path = newName.trim();
		const content = writeInventory(emptyInventory(), formatOf(path));
		try {
			await ansibleWriteFile(project.id, path, content);
			showNew = false;
			await refreshFiles();
			void refreshSync();
			load(path, content);
			mode = 'editor';
		} catch (e) {
			error = String(e);
		}
	}

	// ---- Hosts and groups -------------------------------------------------
	interface VarRow {
		key: string;
		value: string;
	}
	interface HostDraft {
		kind: 'host';
		from: string | null;
		name: string;
		address: string;
		port: string;
		user: string;
		groups: string;
		vars: VarRow[];
	}
	interface GroupDraft {
		kind: 'group';
		from: string | null;
		/** The variables of `all`, which is not a group a person adds. */
		allVars: boolean;
		name: string;
		children: string;
		vars: VarRow[];
	}
	let editing = $state<HostDraft | GroupDraft | null>(null);

	const HOST_KEYS = ['ansible_host', 'ansible_port', 'ansible_user'];

	function rowsOf(vars: Record<string, string>, skip: string[] = []): VarRow[] {
		return Object.entries(vars)
			.filter(([k]) => !skip.includes(k))
			.map(([key, value]) => ({ key, value }));
	}

	function editHost(name: string | null) {
		const h = name ? inv.hosts.find((x) => x.name === name) : null;
		editing = {
			kind: 'host',
			from: name,
			name: h?.name ?? '',
			address: h?.vars.ansible_host ?? '',
			port: h?.vars.ansible_port ?? '',
			user: h?.vars.ansible_user ?? '',
			groups: name ? groupsOfHost(inv, name).join(', ') : '',
			vars: h ? rowsOf(h.vars, HOST_KEYS) : []
		};
	}

	function editGroup(name: string | null) {
		const g = name ? findGroup(inv, name) : null;
		editing = {
			kind: 'group',
			from: g ? name : null,
			allVars: name === 'all',
			name: name === 'all' ? 'all' : (g?.name ?? ''),
			children: g?.children.join(', ') ?? '',
			vars: g ? rowsOf(g.vars) : []
		};
	}

	function splitList(s: string): string[] {
		return s
			.split(',')
			.map((x) => x.trim())
			.filter((x, i, a) => x && a.indexOf(x) === i);
	}

	function varsOf(rows: VarRow[]): Record<string, string> {
		const out: Record<string, string> = {};
		for (const r of rows) if (r.key.trim()) out[r.key.trim()] = r.value;
		return out;
	}

	let draftError = $derived.by(() => {
		const d = editing;
		if (!d) return null;
		const name = d.name.trim();
		if (!name) return t('ansible.inv_name_required');
		if (d.kind === 'host') {
			if (/[\s#;=]/.test(name)) return t('ansible.inv_host_name_bad');
			if (name !== d.from && inv.hosts.some((h) => h.name === name)) return t('ansible.inv_host_exists');
			if (d.port.trim() && !/^\d{1,5}$/.test(d.port.trim())) return t('ansible.inv_port_bad');
			for (const g of splitList(d.groups)) if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(g)) return t('ansible.inv_group_name_bad', { name: g });
		} else {
			if (!d.allVars && (name === 'all' || name === 'ungrouped')) return t('ansible.inv_group_exists');
			if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return t('ansible.inv_group_name_bad', { name });
			if (!d.allVars && name !== d.from && findGroup(inv, name)) return t('ansible.inv_group_exists');
			for (const c of splitList(d.children)) {
				if (c === name) return t('ansible.inv_child_self');
				if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(c)) return t('ansible.inv_group_name_bad', { name: c });
			}
		}
		for (const r of d.vars) if (r.key.trim() && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(r.key.trim())) return t('ansible.inv_var_name_bad', { name: r.key });
		return null;
	});

	function applyDraft() {
		const d = editing;
		if (!d || draftError) return;
		const name = d.name.trim();
		if (d.kind === 'host') {
			if (d.from === null) inv.hosts.push({ name, vars: {} });
			else if (d.from !== name) renameHost(inv, d.from, name);
			const h = inv.hosts.find((x) => x.name === name)!;
			const vars: Record<string, string> = {};
			if (d.address.trim()) vars.ansible_host = d.address.trim();
			if (d.port.trim()) vars.ansible_port = d.port.trim();
			if (d.user.trim()) vars.ansible_user = d.user.trim();
			h.vars = { ...vars, ...varsOf(d.vars) };
			setHostGroups(inv, name, splitList(d.groups));
		} else {
			if (d.from === null) {
				const g0 = { name, hosts: [], children: [], vars: {} };
				if (d.allVars) inv.groups.unshift(g0);
				else inv.groups.push(g0);
			} else if (d.from !== name) renameGroup(inv, d.from, name);
			const g = findGroup(inv, name)!;
			g.vars = varsOf(d.vars);
			const children = d.allVars ? [] : splitList(d.children);
			for (const c of children) if (!findGroup(inv, c)) inv.groups.push({ name: c, hosts: [], children: [], vars: {} });
			g.children = children;
			// `all` with nothing in it is not written.
			if (name === 'all' && Object.keys(g.vars).length === 0) inv.groups = inv.groups.filter((x) => x.name !== 'all');
		}
		editing = null;
	}

	function removeEditing() {
		const d = editing;
		if (!d || d.from === null) {
			editing = null;
			return;
		}
		if (d.kind === 'host') dropHost(inv, d.from);
		else dropGroup(inv, d.from);
		editing = null;
	}

	let shownGroups = $derived(inv.groups.filter((g) => g.name !== 'all' && g.name !== 'ungrouped'));
	let allVars = $derived(findGroup(inv, 'all')?.vars ?? {});

	function hostSummary(vars: Record<string, string>): string {
		const addr = vars.ansible_host ?? '';
		const port = vars.ansible_port ? `:${vars.ansible_port}` : '';
		const user = vars.ansible_user ? ` (${vars.ansible_user})` : '';
		return `${addr}${port}${user}`.trim();
	}

	function extraVarCount(vars: Record<string, string>): number {
		return Object.keys(vars).filter((k) => !HOST_KEYS.includes(k)).length;
	}

	function problemText(p: InventoryProblem): string {
		return t(`ansible.inv_problem_${p.kind}`, { name: p.name });
	}

	// ---- Hosts kept by earlier versions -------------------------------------
	function importLegacy() {
		if (!project) return;
		if (mode === 'text') setMode('editor');
		if (mode !== 'editor') return;
		inv = mergeLegacy($state.snapshot(inv), project.inventoryHosts ?? [], project.inventoryGroups ?? []);
		legacyMerged = true;
	}

	// ---- From sessions ------------------------------------------------------
	// Reach knows every saved session's address, user, key and bastion. Pick
	// the ones that belong in this inventory; nothing is copied that should
	// not be (a password never is).
	let showFromSessions = $state(false);
	let sessions = $state<SessionConfig[]>([]);
	let picked = $state<Set<string>>(new Set());
	let sessionsLoading = $state(false);
	let sessionQuery = $state('');
	let shownSessions = $derived(sessions.filter((s) => pickerMatches(s, sessionQuery)));

	async function openFromSessions() {
		showFromSessions = true;
		picked = new Set();
		sessionQuery = '';
		sessionsLoading = true;
		try {
			// In the session list's order: by folder, then by name.
			const [all, folders] = await Promise.all([sessionList(), sessionListFolders().catch(() => [])]);
			sessions = pickerOrder(all, folders);
		} catch {
			sessions = [];
		} finally {
			sessionsLoading = false;
		}
	}

	function togglePick(id: string) {
		const next = new Set(picked);
		if (next.has(id)) next.delete(id);
		else next.add(id);
		picked = next;
	}

	let present = $derived(new Set(sessions.filter((s) => alreadyInInventory(s, inv)).map((s) => s.id)));

	// Pick by tag: every session with the tag at once. Its tags already
	// become groups, so the tag is a group in the inventory too.
	let sessionTags = $derived(countTags(sessions.map((s) => s.tags)));
	function withTag(tag: string): SessionConfig[] {
		return sessions.filter((s) => hasTag(s.tags, tag) && !present.has(s.id));
	}
	function tagPicked(tag: string): boolean {
		const list = withTag(tag);
		return list.length > 0 && list.every((s) => picked.has(s.id));
	}
	function pickTag(tag: string) {
		const list = withTag(tag);
		const next = new Set(picked);
		const all = tagPicked(tag);
		for (const s of list) {
			if (all) next.delete(s.id);
			else next.add(s.id);
		}
		picked = next;
	}
	let passwordPicked = $derived(sessions.some((s) => picked.has(s.id) && s.auth_method?.type === 'Password'));

	function addPicked() {
		inv = addSessions($state.snapshot(inv), sessions.filter((s) => picked.has(s.id)));
		showFromSessions = false;
		editing = null;
	}

	function vaultName(s: SessionConfig): string | null {
		if (!s.vault_id) return null;
		return vaultState.vaults.get(s.vault_id)?.name ?? null;
	}
</script>

<div class="inventory-panel">
	<div class="toolbar">
		{#if inventoryFiles.length > 0}
			<label class="file-pick">
				<span class="field-label">{t('ansible.inventory')}</span>
				<select class="field-input" value={file ?? ''} onchange={(e) => pickFile((e.currentTarget as HTMLSelectElement).value)}>
					{#if file === null}<option value="">—</option>{/if}
					{#each inventoryFiles as f (f)}
						<option value={f}>{f}</option>
					{/each}
				</select>
			</label>
			<!-- With no inventory yet, the empty state below offers it. -->
			<Button variant="secondary" size="sm" onclick={openNew}>{t('ansible.inv_new_file')}</Button>
		{/if}
		{#if file}
			<div class="segmented" role="tablist">
				<button type="button" role="tab" class:active={mode === 'editor'} aria-selected={mode === 'editor'} onclick={() => setMode('editor')}>{t('ansible.inv_mode_editor')}</button>
				<button type="button" role="tab" class:active={mode === 'text'} aria-selected={mode === 'text'} onclick={() => setMode('text')}>{t('ansible.inv_mode_text')}</button>
			</div>
			<span class="spacer"></span>
			{#if dirty}<span class="dirty">{t('ansible.inv_unsaved')}</span>{/if}
			<Button variant="ghost" size="sm" disabled={!dirty || saving} onclick={revert}>{t('ansible.inv_revert')}</Button>
			<Button variant="primary" size="sm" disabled={!dirty || saving || problems.length > 0} onclick={save}>{t('ansible.save')}</Button>
		{/if}
	</div>

	{#if error}<p class="msg error">{error}</p>{/if}
	{#if parseError}<p class="msg error">{t('ansible.inv_parse_error', { error: parseError })}</p>{/if}

	{#if legacyCount > 0 && file}
		<div class="msg note">
			<span>{t('ansible.inv_legacy', { count: project?.inventoryHosts?.length ?? 0 })}</span>
			{#if !legacyMerged}<Button variant="secondary" size="sm" onclick={importLegacy}>{t('ansible.inv_legacy_add', { file })}</Button>{/if}
		</div>
	{/if}

	{#if loading}
		<p class="empty-text">{t('common.loading')}</p>
	{:else if !file}
		<div class="empty-state">
			<p class="empty-text">{t('ansible.inv_none')}</p>
			<Button variant="primary" size="sm" onclick={openNew}>{t('ansible.inv_new_file')}</Button>
		</div>
	{:else if mode === 'text'}
		<textarea class="text-editor" wrap="off" bind:value={text} spellcheck="false" autocomplete="off" aria-label={file}></textarea>
	{:else}
		{#if commentsWillGo}<p class="msg note">{t('ansible.inv_comments_dropped')}</p>{/if}
		{#if problems.length > 0}
			<ul class="msg error problems">
				{#each problems as p, i (i)}<li>{problemText(p)}</li>{/each}
			</ul>
		{/if}

		<!-- Hosts -->
		<div class="section">
			<div class="section-header">
				<h3 class="section-title">{t('ansible.hosts')} <span class="count">{inv.hosts.length}</span></h3>
				<div class="section-actions">
					<Button variant="secondary" size="sm" onclick={openFromSessions}>{t('ansible.from_sessions')}</Button>
					<Button variant="secondary" size="sm" onclick={() => editHost(null)}>{t('ansible.add_host')}</Button>
				</div>
			</div>
			{#if editing?.kind === 'host' && editing.from === null}
				{@render hostForm()}
			{/if}
			{#if inv.hosts.length === 0}
				<p class="empty-text">{t('ansible.no_hosts')}</p>
			{:else}
				<div class="item-list">
					{#each inv.hosts as host, hi (hi)}
						<div class="item-card" class:editing={editing?.kind === 'host' && editing.from === host.name}>
							{#if editing?.kind === 'host' && editing.from === host.name}
								{@render hostForm()}
							{:else}
								<div class="item-summary" role="button" tabindex="0" onclick={() => editHost(host.name)} onkeydown={(e) => { if (e.key === 'Enter') editHost(host.name); }}>
									<span class="item-name">{host.name}</span>
									<span class="item-detail">{hostSummary(host.vars)}</span>
									<div class="item-tags">
										{#each groupsOfHost(inv, host.name) as g (g)}<span class="tag">{g}</span>{/each}
										{#if extraVarCount(host.vars) > 0}<span class="tag dim">{t('ansible.inv_n_vars', { count: extraVarCount(host.vars) })}</span>{/if}
									</div>
								</div>
							{/if}
						</div>
					{/each}
				</div>
			{/if}
		</div>

		<!-- Groups -->
		<div class="section">
			<div class="section-header">
				<h3 class="section-title">{t('ansible.groups')} <span class="count">{shownGroups.length}</span></h3>
				<div class="section-actions">
					<Button variant="secondary" size="sm" onclick={() => editGroup('all')}>{t('ansible.inv_all_vars')}</Button>
					<Button variant="secondary" size="sm" onclick={() => editGroup(null)}>{t('ansible.add_group')}</Button>
				</div>
			</div>
			{#if editing?.kind === 'group' && (editing.from === null || editing.allVars)}
				<div class="item-card editing">{@render groupForm()}</div>
			{/if}
			{#if Object.keys(allVars).length > 0 && !(editing?.kind === 'group' && editing.allVars)}
				<div class="item-card">
					<div class="item-summary" role="button" tabindex="0" onclick={() => editGroup('all')} onkeydown={(e) => { if (e.key === 'Enter') editGroup('all'); }}>
						<span class="item-name">{t('ansible.inv_all_hosts')}</span>
						<span class="item-detail">{Object.entries(allVars).map(([k, v]) => `${k}=${v}`).join('  ')}</span>
					</div>
				</div>
			{/if}
			{#if shownGroups.length === 0}
				<p class="empty-text">{t('ansible.no_groups')}</p>
			{:else}
				<div class="item-list">
					{#each shownGroups as group, gi (gi)}
						<div class="item-card" class:editing={editing?.kind === 'group' && editing.from === group.name}>
							{#if editing?.kind === 'group' && editing.from === group.name}
								{@render groupForm()}
							{:else}
								<div class="item-summary" role="button" tabindex="0" onclick={() => editGroup(group.name)} onkeydown={(e) => { if (e.key === 'Enter') editGroup(group.name); }}>
									<span class="item-name">{group.name}</span>
									<span class="item-detail">
										{t('ansible.inv_n_hosts', { count: group.hosts.length })}{#if group.children.length > 0}{' · '}{t('ansible.group_children')}: {group.children.join(', ')}{/if}
									</span>
									{#if Object.keys(group.vars).length > 0}
										<div class="item-tags"><span class="tag dim">{t('ansible.inv_n_vars', { count: Object.keys(group.vars).length })}</span></div>
									{/if}
								</div>
							{/if}
						</div>
					{/each}
				</div>
			{/if}
		</div>
	{/if}
</div>

{#snippet varRows(rows: VarRow[])}
	<div class="form-row">
		<span class="field-label">{t('ansible.host_variables')}</span>
		{#each rows as row, i (i)}
			<div class="var-row">
				<input class="field-input mono" bind:value={row.key} placeholder="ansible_become" aria-label={t('ansible.inv_var_name')} />
				<input class="field-input mono" bind:value={row.value} placeholder="true" aria-label={t('ansible.inv_var_value')} />
				<button type="button" class="var-remove" title={t('ansible.remove')} aria-label={t('ansible.remove')} onclick={() => rows.splice(i, 1)}>×</button>
			</div>
		{/each}
		<div><Button variant="ghost" size="sm" onclick={() => rows.push({ key: '', value: '' })}>{t('ansible.inv_add_var')}</Button></div>
	</div>
{/snippet}

{#snippet hostForm()}
	{#if editing?.kind === 'host'}
		<div class="edit-form" class:card={editing.from === null}>
			<div class="form-row">
				<label class="field-label">
					{t('ansible.host_name')}
					<input class="field-input" bind:value={editing.name} placeholder="web1" />
				</label>
			</div>
			<div class="form-row-3">
				<label class="field-label">
					{t('ansible.host_address')}
					<input class="field-input" bind:value={editing.address} placeholder="10.0.0.10" />
				</label>
				<label class="field-label">
					{t('ansible.host_port')}
					<input class="field-input" bind:value={editing.port} placeholder="22" inputmode="numeric" />
				</label>
				<label class="field-label">
					{t('ansible.host_user')}
					<input class="field-input" bind:value={editing.user} placeholder="admin" />
				</label>
			</div>
			<div class="form-row">
				<label class="field-label">
					{t('ansible.host_groups')}
					<input class="field-input" bind:value={editing.groups} placeholder="webservers, production" />
				</label>
			</div>
			{@render varRows(editing.vars)}
			{#if draftError}<p class="msg error">{draftError}</p>{/if}
			<div class="edit-actions">
				{#if editing.from !== null}<Button variant="danger" size="sm" onclick={removeEditing}>{t('ansible.remove')}</Button>{/if}
				<span class="spacer"></span>
				<Button variant="ghost" size="sm" onclick={() => (editing = null)}>{t('common.cancel')}</Button>
				<Button variant="secondary" size="sm" disabled={!!draftError} onclick={applyDraft}>{t('common.ok')}</Button>
			</div>
		</div>
	{/if}
{/snippet}

{#snippet groupForm()}
	{#if editing?.kind === 'group'}
		<div class="edit-form">
			{#if editing.allVars}
				<span class="item-name">{t('ansible.inv_all_hosts')}</span>
			{:else}
				<div class="form-row">
					<label class="field-label">
						{t('ansible.group_name')}
						<input class="field-input" bind:value={editing.name} placeholder="webservers" />
					</label>
				</div>
				<div class="form-row">
					<label class="field-label">
						{t('ansible.group_children')}
						<input class="field-input" bind:value={editing.children} placeholder="child_group1, child_group2" />
					</label>
				</div>
			{/if}
			{@render varRows(editing.vars)}
			{#if draftError}<p class="msg error">{draftError}</p>{/if}
			<div class="edit-actions">
				{#if editing.from !== null && !editing.allVars}<Button variant="danger" size="sm" onclick={removeEditing}>{t('ansible.remove')}</Button>{/if}
				<span class="spacer"></span>
				<Button variant="ghost" size="sm" onclick={() => (editing = null)}>{t('common.cancel')}</Button>
				<Button variant="secondary" size="sm" disabled={!!draftError} onclick={applyDraft}>{t('common.ok')}</Button>
			</div>
		</div>
	{/if}
{/snippet}

<Modal open={pendingFile !== null} onclose={() => (pendingFile = null)} title={t('ansible.inv_discard_title')} maxWidth="420px">
	<p class="modal-text">{t('ansible.inv_discard_text', { file: file ?? '' })}</p>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (pendingFile = null)}>{t('ansible.inv_keep_editing')}</Button>
		<Button variant="danger" onclick={() => { const p = pendingFile; pendingFile = null; if (p) void openFile(p); }}>{t('ansible.inv_discard')}</Button>
	{/snippet}
</Modal>

<Modal open={showNew} onclose={() => (showNew = false)} title={t('ansible.inv_new_file')} maxWidth="460px">
	<Input bind:value={newName} label={t('ansible.inv_new_name')} placeholder="inventory.ini" autocomplete="off" spellcheck={false} />
	<p class="pick-hint">{newError ?? t('ansible.inv_new_hint')}</p>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (showNew = false)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={!!newError || !newName.trim()} onclick={createNew}>{t('ansible.inv_create')}</Button>
	{/snippet}
</Modal>

<Modal open={showFromSessions} onclose={() => (showFromSessions = false)} title={t('ansible.from_sessions_title')} maxWidth="560px">
	{#if sessionsLoading}
		<p class="empty-text">{t('common.loading')}</p>
	{:else if sessions.length === 0}
		<p class="empty-text">{t('ansible.from_sessions_none')}</p>
	{:else}
		{#if sessionTags.length > 0}
			<div class="tag-pick" role="group" aria-label={t('ansible.from_tag')}>
				<span class="tag-pick-label">{t('ansible.from_tag')}</span>
				{#each sessionTags as tag (tag.name)}
					<button
						type="button"
						class="tag-chip"
						class:on={tagPicked(tag.name)}
						disabled={withTag(tag.name).length === 0}
						aria-pressed={tagPicked(tag.name)}
						title={t('ansible.from_tag_title', { tag: tag.name })}
						onclick={() => pickTag(tag.name)}
					>{tag.name} <span class="tag-count">{tag.count}</span></button>
				{/each}
			</div>
		{/if}
		{#if sessions.length >= SEARCH_MIN}
			<div class="pick-search">
				<Input bind:value={sessionQuery} placeholder={t('select.search')} autocomplete="off" spellcheck={false} />
			</div>
		{/if}
		<div class="session-pick">
			{#if shownSessions.length === 0}
				<p class="empty-text">{t('select.no_matches')}</p>
			{/if}
			{#each shownSessions as s (s.id)}
				{@const isPresent = present.has(s.id)}
				<label class="pick-row" class:present={isPresent}>
					<input type="checkbox" checked={picked.has(s.id)} disabled={isPresent} onchange={() => togglePick(s.id)} />
					<span class="pick-main">
						<span class="pick-name">{s.name}</span>
						<span class="pick-detail">{s.username}@{s.host}{s.port !== 22 ? `:${s.port}` : ''}</span>
					</span>
					<span class="pick-tags">
						{#if vaultName(s)}<span class="pick-tag vault">{vaultName(s)}</span>{/if}
						{#if s.auth_method?.type === 'Key'}<span class="pick-tag">KEY</span>{:else if s.auth_method?.type === 'Password'}<span class="pick-tag warn">PW</span>{/if}
						{#if s.jump_chain && s.jump_chain.length > 0}<span class="pick-tag">JUMP</span>{/if}
						{#if isPresent}<span class="pick-tag dim">{t('ansible.already_in_inventory')}</span>{/if}
					</span>
				</label>
			{/each}
		</div>
		{#if passwordPicked}
			<p class="pick-hint">{t('ansible.from_sessions_password_hint')}</p>
		{/if}
		<p class="pick-hint">{t('ansible.from_sessions_hint')}</p>
	{/if}

	{#snippet actions()}
		<Button variant="ghost" onclick={() => (showFromSessions = false)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={picked.size === 0} onclick={addPicked}>
			{t('ansible.add_n_hosts', { count: picked.size })}
		</Button>
	{/snippet}
</Modal>

<style>
	.tag-pick {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		margin-bottom: 10px;
	}

	.tag-pick-label {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		margin-right: 2px;
	}

	.tag-chip {
		padding: 2px 8px;
		border-radius: 999px;
		border: 1px solid var(--color-border-strong);
		background: transparent;
		color: var(--color-text-primary);
		font-size: 0.75rem;
		font-family: inherit;
		cursor: pointer;
	}

	.tag-chip:hover:not(:disabled) {
		border-color: var(--color-accent);
	}

	.tag-chip.on {
		background: var(--color-accent);
		border-color: var(--color-accent);
		color: #fff;
	}

	.tag-chip:disabled {
		opacity: 0.45;
		cursor: default;
	}

	.tag-count {
		opacity: 0.7;
	}

	.section-actions {
		display: flex;
		gap: 6px;
	}

	.pick-search {
		margin-bottom: 8px;
	}

	.session-pick {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 360px;
		overflow-y: auto;
	}

	.pick-row {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto;
		align-items: center;
		gap: 10px;
		padding: 6px 8px;
		border-radius: 6px;
		cursor: pointer;
	}

	.pick-row:hover {
		background: var(--color-surface-hover);
	}

	.pick-row.present {
		opacity: 0.55;
		cursor: default;
	}

	.pick-main {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}

	.pick-name {
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.pick-detail {
		font-size: 0.6875rem;
		font-family: var(--font-mono, monospace);
		color: var(--color-text-tertiary);
	}

	.pick-tags {
		display: flex;
		gap: 4px;
		flex-wrap: wrap;
		justify-content: flex-end;
	}

	.pick-tag {
		font-size: 0.625rem;
		font-weight: 600;
		letter-spacing: 0.04em;
		padding: 1px 6px;
		border-radius: 4px;
		background: var(--color-surface-hover);
		color: var(--color-text-secondary);
	}

	.pick-tag.vault {
		font-weight: 500;
		letter-spacing: 0;
		color: var(--color-text-secondary);
		border: 1px solid var(--color-border);
		background: transparent;
	}

	.pick-tag.warn {
		color: var(--color-warning, #f59e0b);
	}

	.pick-tag.dim {
		font-weight: 500;
		letter-spacing: 0;
		color: var(--color-text-tertiary);
		background: transparent;
	}

	.pick-hint {
		margin: 10px 0 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.inventory-panel {
		flex: 1;
		min-width: 0;
		padding: 16px;
		display: flex;
		flex-direction: column;
		gap: 20px;
		overflow-y: auto;
	}

	.section {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.section-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
	}

	.section-title {
		margin: 0;
		font-size: 0.875rem;
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.empty-text {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		font-style: italic;
	}

	.item-list {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.item-card {
		padding: 10px 12px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border);
		background: var(--color-bg-primary);
	}

	.item-card.editing {
		border-color: var(--color-accent);
	}

	.item-summary {
		cursor: pointer;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.item-name {
		font-size: 0.8125rem;
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.item-detail {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		font-family: monospace;
	}

	.item-tags {
		display: flex;
		gap: 4px;
		flex-wrap: wrap;
	}

	.tag {
		font-size: 0.6875rem;
		padding: 2px 6px;
		border-radius: 3px;
		background: rgba(99, 102, 241, 0.15);
		color: var(--color-accent);
	}

	.edit-form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.form-row {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}


	.field-label {
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.04em;
	}

	.field-input {
		padding: 6px 8px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-elevated);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
		font-family: inherit;
	}

	.field-input:focus {
		outline: none;
		border-color: var(--color-accent);
	}

	.edit-actions {
		display: flex;
		gap: 8px;
		justify-content: flex-end;
	}





	.toolbar {
		display: flex;
		align-items: flex-end;
		gap: 8px;
		flex-wrap: wrap;
	}

	.file-pick {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 200px;
	}

	.segmented {
		display: inline-flex;
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		overflow: hidden;
	}

	.segmented button {
		padding: 5px 10px;
		font-size: 0.75rem;
		background: transparent;
		color: var(--color-text-secondary);
		border: none;
		cursor: pointer;
	}

	.segmented button.active {
		background: var(--color-surface-hover);
		color: var(--color-text-primary);
		font-weight: 600;
	}

	.spacer {
		flex: 1;
	}

	.dirty {
		font-size: 0.75rem;
		color: var(--color-warning, #f59e0b);
		align-self: center;
	}

	.msg {
		margin: 0;
		padding: 8px 10px;
		border-radius: var(--radius-btn);
		font-size: 0.75rem;
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
	}

	.msg.error {
		color: var(--color-danger, #ef4444);
		background: color-mix(in srgb, var(--color-danger, #ef4444) 10%, transparent);
	}

	.msg.note {
		color: var(--color-text-secondary);
		background: var(--color-surface-hover);
	}

	ul.problems {
		display: block;
		padding-left: 24px;
	}

	.empty-state {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 10px;
	}

	.text-editor {
		flex: 1;
		min-height: 320px;
		resize: vertical;
		padding: 10px 12px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-elevated);
		color: var(--color-text-primary);
		font-family: var(--font-mono, monospace);
		font-size: 0.8125rem;
		line-height: 1.5;
		tab-size: 2;
		white-space: pre;
		overflow: auto;
	}

	.count {
		font-weight: 500;
		color: var(--color-text-tertiary);
		margin-left: 4px;
	}

	.form-row-3 {
		display: grid;
		grid-template-columns: 2fr 1fr 1.5fr;
		gap: 10px;
	}

	.form-row-3 .field-label {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.var-row {
		display: grid;
		grid-template-columns: 1fr 1.5fr auto;
		gap: 6px;
		align-items: center;
	}

	.var-remove {
		width: 24px;
		height: 24px;
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		font-size: 1rem;
		border-radius: 4px;
	}

	.var-remove:hover {
		background: var(--color-surface-hover);
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}

	.edit-form.card {
		padding: 10px 12px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-accent);
	}

	.tag.dim {
		background: var(--color-surface-hover);
		color: var(--color-text-secondary);
	}

	.modal-text {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.field-label {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	@container ansible (max-width: 560px) {
		.form-row-3 {
			grid-template-columns: 1fr;
		}
	}
</style>
