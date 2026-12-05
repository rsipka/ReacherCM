<!--
	The Ansible workspace: a run you can read.

	Four tabs a person thinks in — Playbooks, Inventory, Dependencies,
	Vault — under one run bar that always says which engine will run and,
	on Playbooks, what. The result has the whole page below it. Ad hoc is a
	one-off by definition, so it is an action on the run bar, not a tab.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { faTerminal } from '@fortawesome/free-solid-svg-icons';
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getActiveProject,
		setRunServer,
		keepOnDevice,
		getProjectFiles,
		refreshFiles,
		closeProject,
		getWorkspaceTab,
		setWorkspaceTab,
		isInventoryDirty,
		refreshSync,
		getSyncReport,
		syncCounts,
		type AnsibleTab
	} from '#lib/state/ansible.svelte.js';
	import { ansibleReadFile, ansibleWriteFile } from '#lib/ipc/ansible.js';
	import Button from '#lib/components/shared/Button.svelte';
	import type { AnsibleExecutionTarget } from '#lib/ipc/ansible.js';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import AnsibleEnginePicker from './AnsibleEnginePicker.svelte';
	import { isMobile } from '#lib/platform.js';
	import AnsibleRunView from './AnsibleRunView.svelte';
	import AnsiblePlaybookPanel from './AnsiblePlaybookPanel.svelte';
	import AnsibleLoginsPanel from './AnsibleLoginsPanel.svelte';
	import AnsibleAddFiles from './AnsibleAddFiles.svelte';
	import AnsibleGalaxySearch from './AnsibleGalaxySearch.svelte';
	import AnsibleInventoryPanel from './AnsibleInventoryPanel.svelte';
	import AnsibleRolesPanel from './AnsibleRolesPanel.svelte';
	import AnsibleCollectionsPanel from './AnsibleCollectionsPanel.svelte';
	import AnsibleAdHocPanel from './AnsibleAdHocPanel.svelte';
	import AnsibleVaultPanel from './AnsibleVaultPanel.svelte';
	import AnsibleSyncPanel from './AnsibleSyncPanel.svelte';

	let project = $derived(getActiveProject());
	let files = $derived(getProjectFiles());

	// Null until the picker settles on something that can run.
	let target = $state<AnsibleExecutionTarget | null>(null);
	/** A phone or tablet: the project's files live in the app's own storage. */
	const mobile = isMobile();
	let keepBusy = $state(false);
	let keepError = $state<string | null>(null);
	async function keepHere() {
		keepBusy = true;
		keepError = null;
		try {
			await keepOnDevice();
		} catch (e) {
			keepError = String(e);
		} finally {
			keepBusy = false;
		}
	}

	let activeTab = $derived(getWorkspaceTab());
	let showAdHoc = $state(false);

	let selectedFile = $state<string | null>(null);
	let fileContent = $state<string | null>(null);
	let fileLoading = $state(false);
	let leftPanelCollapsed = $state(false);

	let counts = $derived(syncCounts());
	let syncReport = $derived(getSyncReport());
	let syncBadge = $derived(counts.conflict + counts.outgoing + counts.incoming);

	onMount(() => {
		refreshFiles();
		// A project made on another computer has no folder here yet: the
		// Sync tab is where it gets one.
		void refreshSync().then(() => {
			const r = getSyncReport();
			if (r && !r.dirExists) setWorkspaceTab('sync');
		});
	});

	// The open file can be edited in place; these say whether it was.
	let fileDraft = $state('');
	let fileSaving = $state(false);
	let fileError = $state<string | null>(null);
	let fileDirty = $derived(selectedFile !== null && fileContent !== null && fileDraft !== fileContent);

	/** Something unsaved would be lost by `action`: ask first. */
	let pendingLeave = $state<{ action: () => void; what: 'inventory' | 'file' } | null>(null);

	function guard(action: () => void, leavesInventory: boolean, leavesFile: boolean) {
		if (leavesInventory && activeTab === 'inventory' && isInventoryDirty()) pendingLeave = { action, what: 'inventory' };
		else if (leavesFile && fileDirty) pendingLeave = { action, what: 'file' };
		else action();
	}

	function goTab(tab: AnsibleTab) {
		if (tab === activeTab) return;
		guard(() => setWorkspaceTab(tab), true, false);
	}

	function handleFileClick(filename: string) {
		if (filename === selectedFile && activeTab === 'playbooks') return;
		guard(() => void openFile(filename), true, true);
	}

	async function openFile(filename: string) {
		if (!project) return;
		selectedFile = filename;
		fileLoading = true;
		fileContent = null;
		fileError = null;
		setWorkspaceTab('playbooks');
		try {
			fileContent = await ansibleReadFile(project.id, filename);
			fileDraft = fileContent;
		} catch (e) {
			fileContent = null;
			fileError = String(e);
		} finally {
			fileLoading = false;
		}
	}

	async function saveFile() {
		if (!project || !selectedFile || !fileDirty || fileSaving) return;
		fileSaving = true;
		fileError = null;
		try {
			await ansibleWriteFile(project.id, selectedFile, fileDraft);
			fileContent = fileDraft;
			void refreshSync();
		} catch (e) {
			fileError = String(e);
		} finally {
			fileSaving = false;
		}
	}

	function onEditorKeydown(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
			e.preventDefault();
			void saveFile();
		}
	}

	function closeFileViewer() {
		guard(() => {
			selectedFile = null;
			fileContent = null;
			fileDraft = '';
			fileError = null;
		}, false, true);
	}

	function leaveProject() {
		guard(closeProject, true, true);
	}

	/** A run started from the ad hoc dialog shows where every run shows. */
	function onAdHocRun() {
		showAdHoc = false;
		if (!fileDirty) {
			selectedFile = null;
			fileContent = null;
		}
		// Unsaved inventory edits keep their tab; the run shows when they are saved.
		if (!(activeTab === 'inventory' && isInventoryDirty())) setWorkspaceTab('playbooks');
	}
</script>

<div class="workspace">
	{#if leftPanelCollapsed}
		<button type="button" class="panel-expand-btn" onclick={() => leftPanelCollapsed = false} title={t('ansible.show_files')}>
			<svg width="16" height="16" viewBox="0 0 24 24" fill="none">
				<path d="M9 18l6-6-6-6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
			</svg>
		</button>
	{/if}

	<aside class="left-panel" class:collapsed={leftPanelCollapsed}>
		<div class="panel-header">
			<h2 class="project-name">{project?.name ?? ''}</h2>
			<button type="button" class="panel-collapse-btn" onclick={() => leftPanelCollapsed = true} title={t('ansible.hide_files')}>
				<svg width="14" height="14" viewBox="0 0 24 24" fill="none">
					<path d="M15 18l-6-6 6-6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
				</svg>
			</button>
		</div>

		<div class="file-section">
			<div class="section-head">
				<h3 class="section-label">{t('ansible.files')}</h3>
				<AnsibleAddFiles onopen={(path) => handleFileClick(path)} />
			</div>
			{#if files.length === 0}
				<p class="no-files">{t('ansible.no_files')}</p>
			{:else}
				<ul class="file-list">
					{#each files as filename (filename)}
						<li>
							<button
								type="button"
								class="file-item"
								class:active={selectedFile === filename}
								onclick={() => handleFileClick(filename)}
							>
								<svg width="14" height="14" viewBox="0 0 24 24" fill="none" class="file-icon">
									<path d="M14 2H6a2 2 0 00-2 2v16a2 2 0 002 2h12a2 2 0 002-2V8l-6-6z" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
									<path d="M14 2v6h6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
								</svg>
								<span class="file-name">{filename}</span>
							</button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>

		<div class="panel-footer">
			<button type="button" class="back-link" onclick={leaveProject}>
				<svg width="14" height="14" viewBox="0 0 24 24" fill="none">
					<path d="M19 12H5M12 19l-7-7 7-7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
				</svg>
				{t('ansible.back_to_projects')}
			</button>
		</div>
	</aside>

	<main class="right-panel">
		<div class="tab-bar">
			<button class="tab" class:active={activeTab === 'playbooks'} onclick={() => goTab('playbooks')}>{t('ansible.tab_playbooks')}</button>
			<button class="tab" class:active={activeTab === 'inventory'} onclick={() => goTab('inventory')}>{t('ansible.tab_inventory')}</button>
			<button class="tab" class:active={activeTab === 'logins'} onclick={() => goTab('logins')} title={t('ansible.logins_tab_title')}>{t('ansible.tab_logins')}</button>
			<button class="tab" class:active={activeTab === 'dependencies'} onclick={() => goTab('dependencies')}>{t('ansible.tab_dependencies')}</button>
			<button class="tab" class:active={activeTab === 'vault'} onclick={() => goTab('vault')}>{t('ansible.tab_vault')}</button>
			<button class="tab" class:active={activeTab === 'sync'} onclick={() => goTab('sync')} title={t('ansible.sync_tab_title')}>
				{t('ansible.tab_sync')}
				{#if syncBadge > 0}<span class="tab-badge" class:conflict={counts.conflict > 0}>{syncBadge}</span>{/if}
			</button>
		</div>

		<!-- The run bar: engine first, because nothing runs without one. -->
		<div class="run-bar">
			<div class="engine-row">
				<span class="run-label">{t('ansible.engine')}</span>
				{#if project}
					{#key project.id}
						<AnsibleEnginePicker onchange={(t2) => (target = t2)} projectId={project.id} runServer={project.runServer ?? null} onsaveServer={setRunServer} />
					{/key}
				{/if}
				<button
					type="button"
					class="adhoc-btn"
					title={t('ansible.adhoc_open')}
					aria-label={t('ansible.adhoc_open')}
					disabled={!target}
					onclick={() => (showAdHoc = true)}
				>
					<FaIcon icon={faTerminal} size={12} />
					<span>{t('ansible.adhoc')}</span>
				</button>
			</div>
			{#if activeTab === 'playbooks'}
				<AnsiblePlaybookPanel {target} />
			{/if}
		</div>

		{#if syncReport && !syncReport.dirExists && activeTab !== 'sync'}
			<div class="folder-missing" role="alert">
				<span>{t(mobile ? 'devops.folder_missing_mobile' : 'ansible.folder_missing_banner', { path: syncReport.dir })}</span>
				{#if mobile}
					<Button variant="primary" size="sm" disabled={keepBusy} onclick={keepHere}>{t('devops.keep_on_device')}</Button>
				{:else}
					<Button variant="primary" size="sm" onclick={() => goTab('sync')}>{t('ansible.sync_choose_folder')}</Button>
				{/if}
				{#if keepError}<span class="keep-error">{keepError}</span>{/if}
			</div>
		{/if}
		{#if activeTab === 'playbooks'}
			<div class="output-area">
				{#if selectedFile !== null}
					<div class="file-viewer">
						<div class="file-viewer-header">
							<span class="file-viewer-title">{selectedFile}{#if fileDirty}<span class="file-dirty"> •</span>{/if}</span>
							<span class="viewer-spacer"></span>
							{#if fileDirty}
								<Button variant="ghost" size="sm" onclick={() => (fileDraft = fileContent ?? '')}>{t('ansible.inv_revert')}</Button>
								<Button variant="primary" size="sm" disabled={fileSaving} onclick={saveFile}>{t('ansible.save')}</Button>
							{/if}
							<button type="button" class="close-viewer-btn" title={t('ansible.close')} onclick={closeFileViewer}>
								<svg width="16" height="16" viewBox="0 0 24 24" fill="none">
									<path d="M18 6L6 18M6 6l12 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
								</svg>
							</button>
						</div>
						<div class="file-viewer-content">
							{#if fileLoading}
								<span class="loading-text">{t('ansible.loading')}</span>
							{:else if fileError && fileContent === null}
								<span class="loading-text">{fileError}</span>
							{:else}
								<textarea class="file-editor" bind:value={fileDraft} spellcheck="false" autocomplete="off" aria-label={selectedFile} onkeydown={onEditorKeydown}></textarea>
							{/if}
						</div>
					</div>
				{:else}
					<AnsibleRunView />
				{/if}
			</div>
		{:else if activeTab === 'inventory'}
			<div class="tab-content"><AnsibleInventoryPanel /></div>
		{:else if activeTab === 'logins'}
			<div class="tab-content"><AnsibleLoginsPanel /></div>
		{:else if activeTab === 'dependencies'}
			<div class="tab-content">
				<section class="dep-section">
					<h3 class="dep-title">{t('ansible.galaxy_title')}</h3>
					<AnsibleGalaxySearch {target} />
				</section>
				<section class="dep-section">
					<h3 class="dep-title">{t('ansible.roles_title')}</h3>
					<AnsibleRolesPanel {target} />
				</section>
				<section class="dep-section">
					<h3 class="dep-title">{t('ansible.collections_title')}</h3>
					<AnsibleCollectionsPanel {target} />
				</section>
			</div>
		{:else if activeTab === 'sync'}
			<div class="tab-content"><AnsibleSyncPanel /></div>
		{:else if activeTab === 'vault'}
			<div class="tab-content-split">
				<div class="tab-panel"><AnsibleVaultPanel {target} /></div>
				<div class="output-area"><AnsibleRunView /></div>
			</div>
		{/if}
	</main>
</div>

<Modal open={pendingLeave !== null} onclose={() => (pendingLeave = null)} title={t('ansible.inv_discard_title')} maxWidth="420px">
	<p class="leave-text">{pendingLeave?.what === 'file' ? t('ansible.inv_discard_text', { file: selectedFile ?? '' }) : t('ansible.inv_discard_inventory')}</p>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (pendingLeave = null)}>{t('ansible.inv_keep_editing')}</Button>
		<Button variant="danger" onclick={() => { const p = pendingLeave; pendingLeave = null; if (p?.what === 'file') fileDraft = fileContent ?? ''; p?.action(); }}>{t('ansible.inv_discard')}</Button>
	{/snippet}
</Modal>

{#if showAdHoc}
	<Modal open={showAdHoc} title={t('ansible.adhoc_title')} maxWidth="520px" onclose={() => (showAdHoc = false)}>
		<AnsibleAdHocPanel {target} onrun={onAdHocRun} />
	</Modal>
{/if}

<style>
	.keep-error {
		color: var(--color-danger);
		font-size: 0.75rem;
	}

	.workspace {
		display: flex;
		width: 100%;
		height: 100%;
		background: var(--color-bg-primary);
		/* Breakpoints on this box, not the window: the workspace sits beside
		   the rail and the sessions sidebar. */
		container-type: inline-size;
		container-name: ansible;
	}

	/* Left panel */
	.left-panel {
		width: 240px;
		min-width: 240px;
		display: flex;
		flex-direction: column;
		border-right: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		transition: width 0.2s ease, min-width 0.2s ease, opacity 0.2s ease;
	}

	.left-panel.collapsed {
		width: 0;
		min-width: 0;
		overflow: hidden;
		opacity: 0;
		border-right: none;
	}

	.panel-expand-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		min-width: 28px;
		background: var(--color-bg-elevated);
		border: none;
		border-right: 1px solid var(--color-border);
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: color 0.12s ease, background-color 0.12s ease;
	}

	.panel-expand-btn:hover {
		color: var(--color-accent);
		background: var(--color-surface-hover);
	}

	.panel-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 16px;
		border-bottom: 1px solid var(--color-border);
	}

	.panel-collapse-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		background: transparent;
		border: none;
		border-radius: var(--radius-btn);
		color: var(--color-text-secondary);
		cursor: pointer;
		flex-shrink: 0;
		transition: color 0.12s ease, background-color 0.12s ease;
	}

	.panel-collapse-btn:hover {
		color: var(--color-accent);
		background: var(--color-surface-hover);
	}

	.project-name {
		margin: 0;
		font-size: 0.9375rem;
		font-weight: 600;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}

	.file-section {
		flex: 1;
		overflow-y: auto;
		padding: 12px 0;
	}

	.section-label {
		margin: 0 0 8px 0;
		padding: 0 16px;
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.no-files {
		margin: 0;
		padding: 0 16px;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		font-style: italic;
		opacity: 0.6;
	}

	.section-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 6px;
		padding-right: 10px;
		margin-bottom: 6px;
	}

	.section-head .section-label {
		margin-bottom: 0;
	}

	.file-list {
		list-style: none;
		margin: 0;
		padding: 0;
	}

	.file-item {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 16px;
		background: transparent;
		border: none;
		color: var(--color-text-secondary);
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
		cursor: pointer;
		text-align: left;
		transition: background-color 0.12s ease, color 0.12s ease;
	}

	.file-item:hover {
		background: var(--color-surface-hover);
		color: var(--color-text-primary);
	}

	.file-item.active {
		background: var(--color-surface-active);
		color: var(--color-accent);
	}

	.file-icon {
		flex-shrink: 0;
		opacity: 0.6;
	}

	.file-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.panel-footer {
		padding: 12px 16px;
		border-top: 1px solid var(--color-border);
	}

	.back-link {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		background: transparent;
		border: none;
		color: var(--color-text-secondary);
		font-size: 0.8125rem;
		cursor: pointer;
		padding: 0;
		transition: color 0.12s ease;
	}

	.back-link:hover {
		color: var(--color-accent);
	}

	/* Right panel */
	.right-panel {
		flex: 1;
		display: flex;
		flex-direction: column;
		overflow: hidden;
		min-width: 0;
	}

	.folder-missing {
		display: flex;
		align-items: center;
		gap: 12px;
		margin: 12px 16px 0;
		padding: 10px 12px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-warning, #f59e0b);
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.folder-missing span {
		flex: 1;
		min-width: 0;
		overflow-wrap: anywhere;
	}

	.tab-bar {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 0 2px;
		padding: 0 16px;
		border-bottom: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		flex-shrink: 0;
	}

	.tab {
		padding: 10px 14px;
		background: transparent;
		border: none;
		border-bottom: 2px solid transparent;
		color: var(--color-text-secondary);
		font-size: 0.8125rem;
		font-weight: 500;
		cursor: pointer;
		white-space: nowrap;
		transition: color 0.12s ease, border-color 0.12s ease;
	}

	.tab:hover {
		color: var(--color-text-primary);
	}

	.tab.active {
		color: var(--color-accent);
		border-bottom-color: var(--color-accent);
	}

	/* Run bar */
	.run-bar {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 10px 16px 12px;
		border-bottom: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		flex-shrink: 0;
	}

	/* Label, picker, Ad hoc: the button keeps the right edge whatever the
	   picker's hint does in the middle. */
	.engine-row {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto;
		align-items: center;
		gap: 10px;
		min-width: 0;
	}

	.run-label {
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.04em;
		white-space: nowrap;
	}

	/* Ad hoc: the same box as the sessions "+" — an action, not a tab. */
	.adhoc-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		align-self: start;
		height: 30px;
		padding: 0 10px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		background: transparent;
		color: var(--color-accent);
		font-family: inherit;
		font-size: 0.75rem;
		font-weight: 600;
		cursor: pointer;
		white-space: nowrap;
		transition: background-color var(--duration-default, 0.12s) var(--ease-default, ease),
			border-color var(--duration-default, 0.12s) var(--ease-default, ease);
	}

	.adhoc-btn:hover:not(:disabled) {
		background-color: rgba(0, 122, 255, 0.1);
		border-color: color-mix(in srgb, var(--color-accent) 55%, var(--color-border));
	}

	.adhoc-btn:focus-visible {
		outline: 2px solid var(--color-accent);
		outline-offset: 1px;
	}

	.adhoc-btn:disabled {
		opacity: 0.4;
		cursor: not-allowed;
	}

	/* Content */
	.tab-content {
		flex: 1;
		overflow-y: auto;
		min-height: 0;
	}

	.dep-section + .dep-section {
		border-top: 1px solid var(--color-border);
	}

	.dep-title {
		margin: 16px 16px 0;
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--color-text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.tab-content-split {
		flex: 1;
		display: flex;
		flex-direction: column;
		overflow: hidden;
	}

	.tab-panel {
		flex-shrink: 0;
		overflow-y: auto;
		max-height: 40%;
		border-bottom: 1px solid var(--color-border);
	}

	.output-area {
		flex: 1;
		padding: 12px 16px;
		overflow-y: auto;
		min-height: 0;
	}

	.file-viewer {
		display: flex;
		flex-direction: column;
		gap: 8px;
		height: 100%;
	}

	.file-viewer-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-shrink: 0;
	}

	.file-viewer-title {
		font-size: 0.8125rem;
		font-weight: 600;
		color: var(--color-text-primary);
		font-family: var(--font-mono, monospace);
	}

	.close-viewer-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		padding: 0;
		background: transparent;
		border: none;
		border-radius: var(--radius-btn);
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: color 0.12s ease, background-color 0.12s ease;
	}

	.close-viewer-btn:hover {
		color: var(--color-text-primary);
		background: var(--color-surface-hover);
	}

	.file-viewer-content {
		flex: 1;
		overflow: auto;
		padding: 10px 12px;
		border-radius: var(--radius-btn);
		background: color-mix(in srgb, var(--color-bg-primary) 90%, black);
		border: 1px solid var(--color-border);
	}

	.file-editor {
		width: 100%;
		height: 100%;
		min-height: 240px;
		margin: 0;
		padding: 0;
		border: none;
		outline: none;
		resize: none;
		background: transparent;
		font-family: var(--font-mono, monospace);
		font-size: 0.75rem;
		line-height: 1.6;
		color: var(--color-text-primary);
		tab-size: 2;
	}

	.tab-badge {
		display: inline-block;
		min-width: 16px;
		margin-left: 4px;
		padding: 0 5px;
		border-radius: 8px;
		font-size: 0.625rem;
		line-height: 16px;
		text-align: center;
		background: var(--color-accent);
		color: #fff;
	}

	.tab-badge.conflict {
		background: var(--color-danger, #ef4444);
	}

	.file-dirty {
		color: var(--color-warning, #f59e0b);
	}

	.viewer-spacer {
		flex: 1;
	}

	.file-viewer-header {
		gap: 6px;
	}

	.leave-text {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.loading-text {
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		font-style: italic;
	}

	@container ansible (max-width: 640px) {
		/* The file list and the work cannot both fit; the file list yields
		   and comes back through its expand button. */
		.left-panel:not(.collapsed) {
			width: 0;
			min-width: 0;
			overflow: hidden;
			opacity: 0;
			border-right: none;
		}

		.tab {
			padding: 8px 10px;
			font-size: 0.75rem;
		}

		.run-bar {
			padding: 8px 12px 10px;
		}

		.output-area {
			padding: 8px 12px;
		}
	}
</style>
