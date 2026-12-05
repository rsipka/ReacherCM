<!--
	The OpenTofu workspace: a run you can read.

	Three tabs a person thinks in. Overview is the run: a bar that says which
	environment, on which machine, with Validate and Plan; the result below,
	and when a plan is waiting, the gate that applies exactly that plan. Code
	holds the HCL builders as sections. State holds state, graph, workspaces
	and backend, and at its foot the one action that must never be a
	sibling of Plan: Destroy, behind a typed confirmation.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { faEllipsis, faGear } from '@fortawesome/free-solid-svg-icons';
	import { isMobile } from '#lib/platform.js';
	import RunServerDialog from '#lib/components/devops/RunServerDialog.svelte';
	import { sessionList, type SessionConfig } from '#lib/ipc/sessions.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getActiveProject,
		getProjectFiles,
		isCommandRunning,
		runCommand,
		refreshFiles,
		closeProject,
		getWorkspaceTab,
		setWorkspaceTab,
		getCodeSection,
		setCodeSection,
		getStateSection,
		setStateSection,
		getActiveEnvironmentName,
		getActiveBackend,
		getActiveEncryption,
		isPlanPending,
		discardPlan,
		formatFiles,
		isFmtRunning,
		loadPlanSummary,
		loadBinaryStatus,
		getSyncReport,
		getSyncError,
		isSyncBusy,
		syncCounts,
		refreshSync,
		saveToVault,
		getFromVault,
		syncVaultNow,
		setProjectDir,
		setRunServer,
		keepOnDevice,
		type TofuTab,
		type TofuCodeSection,
		type TofuStateSection
	} from '#lib/state/tofu.svelte.js';
	import { tofuReadFile, tofuWriteFile, tofuDeleteFile, tofuSyncDiff } from '#lib/ipc/tofu.js';
	import ProjectSyncPanel, { type ProjectSyncApi } from '#lib/components/devops/ProjectSyncPanel.svelte';
	import TofuSecretsPanel from './TofuSecretsPanel.svelte';
	import type { TofuCommandRequest, TofuExecutionTarget } from '#lib/ipc/tofu.js';
	import { sshListConnections, type ConnectionInfo } from '#lib/ipc/ssh.js';
	import Button from '#lib/components/shared/Button.svelte';
	import FaIcon from '#lib/components/shared/FaIcon.svelte';
	import TofuRunView from './TofuRunView.svelte';
	import TofuVersionControl from './TofuVersionControl.svelte';
	import TofuProviderPanel from './TofuProviderPanel.svelte';
	import TofuVariablePanel from './TofuVariablePanel.svelte';
	import TofuResourcePanel from './TofuResourcePanel.svelte';
	import TofuEnvironmentPanel from './TofuEnvironmentPanel.svelte';
	import TofuStatePanel from './TofuStatePanel.svelte';
	import TofuGraphPanel from './TofuGraphPanel.svelte';
	import TofuOutputPanel from './TofuOutputPanel.svelte';
	import TofuBackendPanel from './TofuBackendPanel.svelte';
	import TofuDataSourcePanel from './TofuDataSourcePanel.svelte';
	import TofuLocalsPanel from './TofuLocalsPanel.svelte';
	import TofuModulePanel from './TofuModulePanel.svelte';
	import TofuWorkspacePanel from './TofuWorkspacePanel.svelte';
	import TofuPlanViewer from './TofuPlanViewer.svelte';
	import TofuHclPreview from './TofuHclPreview.svelte';

	let project = $derived(getActiveProject());
	let files = $derived(getProjectFiles());
	let running = $derived(isCommandRunning());
	let fmtRunning = $derived(isFmtRunning());

	let connections = $state<ConnectionInfo[]>([]);
	// 'local', 'server' (the project's server) or an open SSH connection's id.
	let engine = $state('local');
	/** A phone or tablet: nothing runs here, only on a server. */
	const mobile = isMobile();
	let serverDialog = $state(false);
	let savedSessions = $state<SessionConfig[]>([]);
	let serverName = $derived.by(() => {
		const id = project?.runServer?.sessionId;
		if (!id) return null;
		return savedSessions.find((s) => s.id === id)?.name ?? t('devops.server_unknown');
	});
	// Each project opens on where it runs: its server when it has one, and
	// always on a phone.
	let engineFor = $state<string | null>(null);
	$effect(() => {
		const p = project;
		if (!p || engineFor === p.id) return;
		engineFor = p.id;
		engine = p.runServer || mobile ? 'server' : 'local';
	});

	function onEngine(e: Event) {
		const v = (e.currentTarget as HTMLSelectElement).value;
		if (v === 'server' && !project?.runServer) {
			// Nothing chosen yet: ask, and stay where it was until saved.
			(e.currentTarget as HTMLSelectElement).value = engine;
			serverDialog = true;
			return;
		}
		engine = v;
	}

	async function saveServer(server: import('#lib/ipc/devops-server.js').RunServer | null) {
		await setRunServer(server);
		engine = server ? 'server' : mobile ? 'server' : 'local';
	}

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
	let autoApprove = $state(false);

	let activeTab = $derived(getWorkspaceTab());
	let codeSection = $derived(getCodeSection());
	let stateSection = $derived(getStateSection());
	let activeEnvName = $derived(getActiveEnvironmentName());
	let backend = $derived(getActiveBackend());
	let encryption = $derived(getActiveEncryption());
	let planPending = $derived(isPlanPending());

	let showHclPreview = $state(false);
	let showPlanViewer = $state(false);
	let moreOpen = $state(false);
	let moreEl = $state<HTMLDivElement | undefined>();
	let destroyConfirm = $state('');

	let selectedFile = $state<string | null>(null);
	let fileContent = $state<string | null>(null);
	let fileDraft = $state('');
	let fileLoading = $state(false);
	let fileSaving = $state(false);
	let fileError = $state<string | null>(null);
	let fileDirty = $derived(selectedFile !== null && fileContent !== null && fileDraft !== fileContent);
	/** Another file asked for while this one has unsaved changes. */
	let pendingFile = $state<string | null>(null);
	let confirmDelete = $state(false);
	let newFileOpen = $state(false);
	let newFileName = $state('');
	let leftPanelCollapsed = $state(false);

	let syncReport = $derived(getSyncReport());
	let counts = $derived(syncCounts());
	let syncBadge = $derived(counts.outgoing + counts.incoming + counts.conflict);

	const syncApi: ProjectSyncApi = {
		projectId: () => getActiveProject()?.id ?? null,
		report: getSyncReport,
		busy: isSyncBusy,
		error: getSyncError,
		refresh: refreshSync,
		save: saveToVault,
		get: getFromVault,
		vaultNow: syncVaultNow,
		setDir: setProjectDir,
		diff: tofuSyncDiff
	};

	function goTab(tab: TofuTab) {
		setWorkspaceTab(tab);
	}

	const CODE_SECTIONS: { id: TofuCodeSection; key: string }[] = [
		{ id: 'providers', key: 'tofu.tab_providers' },
		{ id: 'variables', key: 'tofu.tab_variables' },
		{ id: 'resources', key: 'tofu.tab_resources' },
		{ id: 'data_sources', key: 'tofu.tab_data_sources' },
		{ id: 'locals', key: 'tofu.tab_locals' },
		{ id: 'modules', key: 'tofu.tab_modules' },
		{ id: 'outputs', key: 'tofu.tab_outputs' },
		{ id: 'environments', key: 'tofu.tab_environments' }
	];

	const STATE_SECTIONS: { id: TofuStateSection; key: string }[] = [
		{ id: 'state', key: 'tofu.tab_state' },
		{ id: 'graph', key: 'tofu.tab_graph' },
		{ id: 'workspaces', key: 'tofu.tab_workspaces' },
		{ id: 'backend', key: 'tofu.tab_backend' }
	];

	onMount(() => {
		refreshFiles();
		loadConnections();
		loadBinaryStatus();
		sessionList()
			.then((all) => (savedSessions = all))
			.catch(() => {});
		void refreshSync();
	});

	$effect(() => {
		if (!moreOpen) return;
		const onDown = (e: MouseEvent) => {
			if (moreEl && !moreEl.contains(e.target as Node)) moreOpen = false;
		};
		const onKey = (e: KeyboardEvent) => {
			if (e.key === 'Escape') moreOpen = false;
		};
		window.addEventListener('mousedown', onDown);
		window.addEventListener('keydown', onKey);
		return () => {
			window.removeEventListener('mousedown', onDown);
			window.removeEventListener('keydown', onKey);
		};
	});

	async function loadConnections() {
		try {
			connections = await sshListConnections();
		} catch {
			connections = [];
		}
	}

	function buildTarget(): TofuExecutionTarget {
		if (engine === 'server') return { type: 'server' };
		if (engine !== 'local' && connections.some((c) => c.id === engine)) {
			return { type: 'ssh', connectionId: engine };
		}
		return { type: 'local' };
	}

	/** Every run shows in Overview, whichever tab started it. */
	function handleRunCommand(command: TofuCommandRequest['command'], approve = autoApprove) {
		if (!project) return;
		moreOpen = false;
		showPlanViewer = false;
		if (!fileDirty) closeFileViewer();
		setWorkspaceTab('overview');
		const request: TofuCommandRequest = {
			projectId: project.id,
			command,
			target: buildTarget(),
			autoApprove: approve,
			varFile: activeEnvName ? `${activeEnvName}.tfvars` : null,
			extraArgs: []
		};
		runCommand(request);
	}

	function handleDestroy() {
		if (!project || destroyConfirm !== project.name) return;
		destroyConfirm = '';
		handleRunCommand('destroy', true);
	}

	async function handleFormat() {
		moreOpen = false;
		await formatFiles(buildTarget());
	}

	async function handleViewPlan() {
		moreOpen = false;
		await loadPlanSummary(buildTarget());
		showPlanViewer = true;
	}

	function handleFileClick(filename: string) {
		if (fileDirty && filename !== selectedFile) {
			pendingFile = filename;
			return;
		}
		void openFile(filename);
	}

	async function openFile(filename: string) {
		if (!project) return;
		pendingFile = null;
		confirmDelete = false;
		selectedFile = filename;
		fileLoading = true;
		fileContent = null;
		fileError = null;
		setWorkspaceTab('overview');
		try {
			fileContent = await tofuReadFile(project.id, filename);
			fileDraft = fileContent;
		} catch (e) {
			fileContent = null;
			fileError = String(e);
		} finally {
			fileLoading = false;
		}
	}

	async function saveFile(): Promise<boolean> {
		if (!project || !selectedFile || fileSaving) return false;
		if (!fileDirty) return true;
		fileSaving = true;
		fileError = null;
		try {
			await tofuWriteFile(project.id, selectedFile, fileDraft);
			fileContent = fileDraft;
			void refreshSync();
			return true;
		} catch (e) {
			fileError = String(e);
			return false;
		} finally {
			fileSaving = false;
		}
	}

	/** Leave a file with unsaved changes: save them, or throw them away. */
	async function settlePending(save: boolean) {
		const next = pendingFile;
		if (save && !(await saveFile())) return;
		pendingFile = null;
		if (next === '') {
			selectedFile = null;
			fileContent = null;
		} else if (next) {
			await openFile(next);
		}
	}

	async function deleteFile() {
		if (!project || !selectedFile) return;
		try {
			await tofuDeleteFile(project.id, selectedFile);
			selectedFile = null;
			fileContent = null;
			confirmDelete = false;
			await refreshFiles();
			void refreshSync();
		} catch (e) {
			fileError = String(e);
		}
	}

	async function createFile() {
		const name = newFileName.trim().replace(/\\/g, '/');
		if (!project || !name) return;
		if (files.includes(name)) {
			newFileOpen = false;
			newFileName = '';
			handleFileClick(name);
			return;
		}
		try {
			await tofuWriteFile(project.id, name, '');
			newFileOpen = false;
			newFileName = '';
			await refreshFiles();
			void refreshSync();
			handleFileClick(name);
		} catch (e) {
			fileError = String(e);
		}
	}

	function onEditorKeydown(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
			e.preventDefault();
			void saveFile();
		}
	}

	function closeFileViewer() {
		if (fileDirty) {
			pendingFile = '';
			return;
		}
		selectedFile = null;
		fileContent = null;
		confirmDelete = false;
	}

	let whatLine = $derived.by(() => {
		const parts: string[] = [];
		parts.push(activeEnvName ? `${activeEnvName}.tfvars` : t('tofu.no_var_file'));
		if (encryption?.enabled) parts.push(t('tofu.state_encrypted'));
		parts.push(t('tofu.backend_is', { backend: backend?.backendType ?? 'local' }));
		return parts.join(' · ');
	});
</script>

<div class="workspace">
	{#if leftPanelCollapsed}
		<button type="button" class="panel-expand-btn" onclick={() => leftPanelCollapsed = false} title={t('tofu.show_files')}>
			<svg width="16" height="16" viewBox="0 0 24 24" fill="none">
				<path d="M9 18l6-6-6-6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
			</svg>
		</button>
	{/if}

	<aside class="left-panel" class:collapsed={leftPanelCollapsed}>
		<div class="panel-header">
			<h2 class="project-name">{project?.name ?? ''}</h2>
			<button type="button" class="panel-collapse-btn" onclick={() => leftPanelCollapsed = true} title={t('tofu.hide_files')}>
				<svg width="14" height="14" viewBox="0 0 24 24" fill="none">
					<path d="M15 18l-6-6 6-6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
				</svg>
			</button>
		</div>

		<div class="file-section">
			<div class="section-head">
				<h3 class="section-label">{t('tofu.files')}</h3>
				<button type="button" class="add-file-btn" title={t('tofu.new_file')} aria-label={t('tofu.new_file')} onclick={() => (newFileOpen = !newFileOpen)}>+</button>
			</div>
			{#if newFileOpen}
				<form class="new-file" onsubmit={(e) => { e.preventDefault(); void createFile(); }}>
					<!-- svelte-ignore a11y_autofocus -->
					<input
						class="new-file-input mono"
						bind:value={newFileName}
						placeholder="modules/vm/main.tf"
						aria-label={t('tofu.new_file')}
						spellcheck="false"
						autocomplete="off"
						autofocus
						onkeydown={(e) => { if (e.key === 'Escape') { newFileOpen = false; newFileName = ''; } }}
					/>
				</form>
			{/if}
			{#if files.length === 0}
				<p class="no-files">{t('tofu.no_files')}</p>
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
			<button type="button" class="back-link" onclick={closeProject}>
				<svg width="14" height="14" viewBox="0 0 24 24" fill="none">
					<path d="M19 12H5M12 19l-7-7 7-7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
				</svg>
				{t('tofu.back_to_projects')}
			</button>
		</div>
	</aside>

	<main class="right-panel">
		<div class="tab-bar">
			<button class="tab" class:active={activeTab === 'overview'} onclick={() => setWorkspaceTab('overview')}>{t('tofu.tab_overview')}</button>
			<button class="tab" class:active={activeTab === 'code'} onclick={() => setWorkspaceTab('code')}>{t('tofu.tab_code')}</button>
			<button class="tab" class:active={activeTab === 'state'} onclick={() => setWorkspaceTab('state')}>{t('tofu.tab_state')}</button>
			<button class="tab" class:active={activeTab === 'secrets'} onclick={() => goTab('secrets')} title={t('tofu.secrets_tab_title')}>{t('tofu.tab_secrets')}</button>
			<button class="tab" class:active={activeTab === 'sync'} onclick={() => goTab('sync')} title={t('ansible.sync_tab_title')}>
				{t('ansible.tab_sync')}
				{#if syncBadge > 0}<span class="tab-badge" class:conflict={counts.conflict > 0}>{syncBadge}</span>{/if}
			</button>
			<div class="tab-spacer"></div>
			{#if !mobile}<div class="tab-side"><TofuVersionControl /></div>{/if}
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

		{#if activeTab === 'overview'}
			<!-- The run bar: what will run, where, and the two buttons that matter. -->
			<div class="run-bar">
				<div class="what">
					<span class="what-name">{activeEnvName ?? t('tofu.env_default')}</span>
					<span class="what-detail mono">{whatLine}</span>
					<select class="engine-select" value={engine} onchange={onEngine} onfocus={loadConnections} title={t('tofu.execution_target')}>
						{#if !mobile}
							<option value="local">{t('tofu.target_local')}</option>
						{/if}
						<option value="server">{serverName ? t('devops.server_option', { name: serverName }) : t('devops.server_option_choose')}</option>
						{#if !mobile}
							{#each connections as conn (conn.id)}
								<option value={conn.id}>{t('tofu.target_remote')} · {conn.username}@{conn.host}</option>
							{/each}
						{/if}
					</select>
					{#if engine === 'server'}
						<button class="server-gear" onclick={() => (serverDialog = true)} title={t('devops.server_title')} aria-label={t('devops.server_title')}>
							<FaIcon icon={faGear} />
						</button>
					{/if}
				</div>
				<div class="acts">
					<Button variant="secondary" size="sm" disabled={running} onclick={() => handleRunCommand('validate')}>
						{t('tofu.validate')}
					</Button>
					<Button variant="primary" size="sm" disabled={running} onclick={() => handleRunCommand('plan')}>
						{t('tofu.plan')}
					</Button>
					<div class="more-wrap" bind:this={moreEl}>
						<button
							type="button"
							class="more-btn"
							class:open={moreOpen}
							title={t('tofu.more_actions')}
							aria-label={t('tofu.more_actions')}
							aria-haspopup="menu"
							aria-expanded={moreOpen}
							onclick={() => (moreOpen = !moreOpen)}
						>
							<FaIcon icon={faEllipsis} size={13} />
						</button>
						{#if moreOpen}
							<div class="menu" role="menu">
								<button class="menu-item" role="menuitem" disabled={running} onclick={() => handleRunCommand('init')}><span>{t('tofu.init')}</span></button>
								<button class="menu-item" role="menuitem" disabled={running} onclick={() => handleRunCommand('test')}><span>{t('tofu.test')}</span></button>
								<button class="menu-item" role="menuitem" disabled={running || fmtRunning} onclick={handleFormat}><span>{t('tofu.format')}</span></button>
								<div class="menu-sep"></div>
								<button class="menu-item" role="menuitem" disabled={running} onclick={() => handleRunCommand('apply')}><span>{t('tofu.apply')}</span></button>
								<button class="menu-item" role="menuitem" disabled={running || !planPending} onclick={handleViewPlan}><span>{t('tofu.plan_view')}</span></button>
								<div class="menu-sep"></div>
								<label class="menu-item menu-toggle">
									<span>{t('tofu.auto_approve')}</span>
									<input type="checkbox" bind:checked={autoApprove} />
								</label>
							</div>
						{/if}
					</div>
				</div>
			</div>

			<div class="output-area">
				{#if selectedFile !== null}
					<div class="file-viewer">
						<div class="file-viewer-header">
							<span class="file-viewer-title">{selectedFile}{#if fileDirty}<span class="file-dirty"> •</span>{/if}</span>
							<span class="viewer-spacer"></span>
							{#if pendingFile !== null}
								<span class="pending-text">{t('tofu.file_unsaved', { file: selectedFile })}</span>
								<Button variant="ghost" size="sm" onclick={() => settlePending(false)}>{t('tofu.file_discard')}</Button>
								<Button variant="primary" size="sm" disabled={fileSaving} onclick={() => settlePending(true)}>{t('ansible.save')}</Button>
							{:else if confirmDelete}
								<span class="pending-text">{t('tofu.file_delete_confirm')}</span>
								<Button variant="ghost" size="sm" onclick={() => (confirmDelete = false)}>{t('common.cancel')}</Button>
								<Button variant="danger" size="sm" onclick={deleteFile}>{t('common.delete')}</Button>
							{:else if fileDirty}
								<Button variant="ghost" size="sm" onclick={() => (fileDraft = fileContent ?? '')}>{t('ansible.inv_revert')}</Button>
								<Button variant="primary" size="sm" disabled={fileSaving} onclick={saveFile}>{t('ansible.save')}</Button>
							{:else if fileContent !== null}
								<Button variant="ghost" size="sm" onclick={() => (confirmDelete = true)}>{t('common.delete')}</Button>
							{/if}
							<button type="button" class="close-viewer-btn" title={t('tofu.close')} onclick={closeFileViewer}>
								<svg width="16" height="16" viewBox="0 0 24 24" fill="none">
									<path d="M18 6L6 18M6 6l12 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
								</svg>
							</button>
						</div>
						{#if fileError && fileContent !== null}<p class="file-error">{fileError}</p>{/if}
						<div class="file-viewer-content">
							{#if fileLoading}
								<span class="loading-text">{t('tofu.loading')}</span>
							{:else if fileError && fileContent === null}
								<span class="loading-text">{fileError}</span>
							{:else}
								<textarea class="file-editor" bind:value={fileDraft} spellcheck="false" autocomplete="off" aria-label={selectedFile} onkeydown={onEditorKeydown}></textarea>
							{/if}
						</div>
					</div>
				{:else}
					{#if planPending && !running}
						<!-- The review gate. Apply here applies the saved plan, never a fresh one. -->
						<div class="gate">
							<span class="gate-text">{t('tofu.plan_gate')}</span>
							<div class="gate-acts">
								<button type="button" class="gate-link" onclick={showPlanViewer ? () => (showPlanViewer = false) : handleViewPlan}>
									{showPlanViewer ? t('tofu.plan_gate_result') : t('tofu.plan_gate_full')}
								</button>
								<Button variant="secondary" size="sm" onclick={discardPlan}>{t('tofu.plan_discard')}</Button>
								<Button variant="primary" size="sm" onclick={() => handleRunCommand('apply', false)}>{t('tofu.plan_apply_this')}</Button>
							</div>
						</div>
					{/if}
					{#if showPlanViewer}
						<TofuPlanViewer />
					{:else}
						<TofuRunView />
					{/if}
				{/if}
			</div>
		{:else if activeTab === 'code'}
			<div class="section-nav">
				{#each CODE_SECTIONS as s (s.id)}
					<button class="section-btn" class:active={codeSection === s.id} onclick={() => setCodeSection(s.id)}>{t(s.key)}</button>
				{/each}
				<div class="tab-spacer"></div>
				<Button variant="secondary" size="sm" onclick={() => showHclPreview = true}>{t('tofu.generate_hcl')}</Button>
			</div>
			<div class="tab-content">
				{#if codeSection === 'providers'}
					<TofuProviderPanel target={buildTarget()} />
				{:else if codeSection === 'variables'}
					<TofuVariablePanel />
				{:else if codeSection === 'resources'}
					<TofuResourcePanel />
				{:else if codeSection === 'data_sources'}
					<TofuDataSourcePanel />
				{:else if codeSection === 'locals'}
					<TofuLocalsPanel />
				{:else if codeSection === 'modules'}
					<TofuModulePanel />
				{:else if codeSection === 'outputs'}
					<TofuOutputPanel target={buildTarget()} />
				{:else if codeSection === 'environments'}
					<TofuEnvironmentPanel />
				{/if}
			</div>
		{:else if activeTab === 'secrets'}
			<div class="tab-content"><TofuSecretsPanel /></div>
		{:else if activeTab === 'sync'}
			<div class="tab-content"><ProjectSyncPanel api={syncApi} /></div>
		{:else}
			<div class="section-nav">
				{#each STATE_SECTIONS as s (s.id)}
					<button class="section-btn" class:active={stateSection === s.id} onclick={() => setStateSection(s.id)}>{t(s.key)}</button>
				{/each}
			</div>
			<div class="tab-content">
				{#if stateSection === 'state'}
					<TofuStatePanel target={buildTarget()} />
					<!-- Destroy lives with the state it erases, behind the project's own name. -->
					<section class="danger">
						<h3 class="danger-title">{t('tofu.danger_zone')}</h3>
						<p class="danger-text">{t('tofu.destroy_explain')}</p>
						<div class="danger-row">
							<input
								type="text"
								class="danger-input mono"
								placeholder={t('tofu.destroy_type_name', { name: project?.name ?? '' })}
								bind:value={destroyConfirm}
								autocomplete="off"
								spellcheck="false"
							/>
							<Button variant="danger" size="sm" disabled={running || !project || destroyConfirm !== project.name} onclick={handleDestroy}>
								{t('tofu.destroy')}
							</Button>
						</div>
					</section>
				{:else if stateSection === 'graph'}
					<TofuGraphPanel />
				{:else if stateSection === 'workspaces'}
					<TofuWorkspacePanel target={buildTarget()} />
				{:else if stateSection === 'backend'}
					<TofuBackendPanel />
				{/if}
			</div>
		{/if}
	</main>
</div>

{#if showHclPreview}
	<TofuHclPreview onclose={() => showHclPreview = false} />
{/if}

{#if project}
	<RunServerDialog open={serverDialog} tool="tofu" projectId={project.id} server={project.runServer ?? null} onclose={() => (serverDialog = false)} onsave={saveServer} />
{/if}

<style>
	.server-gear {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		padding: 0;
		background: none;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.server-gear:hover {
		color: var(--color-text-primary);
		background: var(--color-bg-hover, var(--color-bg-secondary));
	}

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
		   the rail and the sessions sidebar, so a 1300px window can hand it
		   700px. */
		container-type: inline-size;
		container-name: tofu;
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
		padding: 4px 0;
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
		min-width: 0;
		overflow: hidden;
	}

	.tab-bar {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 0 2px;
		padding: 0 12px;
		border-bottom: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		flex-shrink: 0;
	}

	.tab {
		padding: 10px 12px;
		background: transparent;
		border: none;
		border-bottom: 2px solid transparent;
		color: var(--color-text-secondary);
		font-size: 0.8125rem;
		font-weight: 500;
		cursor: pointer;
		transition: color 0.12s ease, border-color 0.12s ease;
		white-space: nowrap;
		flex-shrink: 0;
	}

	.tab:hover {
		color: var(--color-text-primary);
	}

	.tab.active {
		color: var(--color-accent);
		border-bottom-color: var(--color-accent);
	}

	.tab-spacer {
		flex: 1;
	}

	.tab-side {
		display: flex;
		align-items: center;
		padding: 6px 4px;
		min-width: 0;
		max-width: 100%;
	}

	/* Run bar */
	.run-bar {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-wrap: wrap;
		gap: 10px 16px;
		padding: 10px 16px;
		border-bottom: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		flex-shrink: 0;
	}

	.what {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 6px 10px;
		min-width: 0;
		flex: 1 1 320px;
	}

	.what-name {
		font-size: 0.875rem;
		font-weight: 600;
		color: var(--color-text-primary);
		white-space: nowrap;
	}

	.what-detail {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}

	.engine-select {
		padding: 5px 10px;
		font-size: 0.8125rem;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		font-family: inherit;
		max-width: 260px;
		outline: none;
		cursor: pointer;
	}

	.engine-select:focus {
		border-color: var(--color-accent);
	}

	.acts {
		display: flex;
		align-items: center;
		gap: 6px;
		margin-left: auto;
	}

	.more-wrap {
		position: relative;
	}

	.more-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 30px;
		height: 30px;
		padding: 0;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
	}

	.more-btn:hover,
	.more-btn.open {
		color: var(--color-text-primary);
		background: var(--color-surface-hover);
	}

	.more-btn:focus-visible {
		outline: 2px solid var(--color-accent);
		outline-offset: 1px;
	}

	.menu {
		position: absolute;
		right: 0;
		top: calc(100% + 4px);
		z-index: 30;
		min-width: 200px;
		padding: 4px;
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border);
		border-radius: 8px;
		box-shadow: var(--shadow-elevated, 0 8px 32px rgba(0, 0, 0, 0.35));
	}

	.menu-item {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 7px 10px;
		border: none;
		border-radius: 5px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		text-align: left;
		font-family: inherit;
		font-size: 0.8125rem;
		white-space: nowrap;
	}

	.menu-item:hover:not(:disabled),
	.menu-item:focus-visible {
		background: var(--color-surface-hover);
		color: var(--color-text-primary);
		outline: none;
	}

	.menu-item:disabled {
		opacity: 0.4;
		cursor: not-allowed;
	}

	.menu-item span {
		flex: 1;
	}

	.menu-toggle input {
		accent-color: var(--color-accent);
		margin: 0;
	}

	.menu-sep {
		height: 1px;
		margin: 4px 6px;
		background: var(--color-border);
	}

	/* Section nav inside Code and State */
	.section-nav {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 4px;
		padding: 8px 12px;
		border-bottom: 1px solid var(--color-border);
		background: var(--color-bg-elevated);
		flex-shrink: 0;
	}

	.section-btn {
		padding: 5px 10px;
		border: 1px solid transparent;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		font-family: inherit;
		font-size: 0.75rem;
		font-weight: 500;
		cursor: pointer;
		white-space: nowrap;
		transition: color 0.12s ease, background-color 0.12s ease;
	}

	.section-btn:hover {
		color: var(--color-text-primary);
		background: var(--color-surface-hover);
	}

	.section-btn.active {
		color: var(--color-accent);
		background: color-mix(in srgb, var(--color-accent) 12%, transparent);
	}

	.tab-content {
		flex: 1;
		overflow-y: auto;
		padding: 16px;
	}

	/* Output */
	.output-area {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 16px;
		overflow: hidden;
		min-height: 0;
	}

	.gate {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-wrap: wrap;
		gap: 8px 12px;
		padding: 10px 12px;
		border: 1px solid color-mix(in srgb, var(--color-accent) 40%, var(--color-border));
		border-radius: var(--radius-btn);
		background: color-mix(in srgb, var(--color-accent) 8%, var(--color-bg-elevated));
		flex-shrink: 0;
	}

	.gate-text {
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		flex: 1 1 200px;
	}

	.gate-acts {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}

	.gate-link {
		background: transparent;
		border: none;
		padding: 4px 6px;
		color: var(--color-accent);
		font-family: inherit;
		font-size: 0.8125rem;
		cursor: pointer;
	}

	.gate-link:hover {
		text-decoration: underline;
	}

	/* Danger zone */
	.danger {
		margin-top: 24px;
		padding: 14px 16px;
		border: 1px solid color-mix(in srgb, var(--color-danger, #ff453a) 40%, var(--color-border));
		border-radius: var(--radius-btn);
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.danger-title {
		margin: 0;
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--color-danger, #ff453a);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.danger-text {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		max-width: 60ch;
	}

	.danger-row {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px;
	}

	.danger-input {
		flex: 1 1 200px;
		max-width: 320px;
		padding: 6px 10px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
	}

	.danger-input:focus {
		outline: none;
		border-color: var(--color-danger, #ff453a);
	}

	/* File viewer */
	.file-viewer {
		display: flex;
		flex-direction: column;
		height: 100%;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		overflow: hidden;
	}

	.file-viewer-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px 12px;
		background: var(--color-bg-elevated);
		border-bottom: 1px solid var(--color-border);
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
		width: 24px;
		height: 24px;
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
		padding: 12px;
		background: color-mix(in srgb, var(--color-bg-primary) 90%, black);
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

	.file-dirty {
		color: var(--color-warning, #f59e0b);
	}

	.viewer-spacer {
		flex: 1;
	}

	.pending-text {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.file-error {
		margin: 0;
		padding: 6px 12px;
		font-size: 0.75rem;
		color: var(--color-danger, #ef4444);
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
		margin: 0;
	}

	.add-file-btn {
		width: 22px;
		height: 22px;
		padding: 0;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
		background: transparent;
		color: var(--color-text-secondary);
		font-size: 0.875rem;
		line-height: 1;
		cursor: pointer;
	}

	.add-file-btn:hover {
		color: var(--color-accent);
		border-color: var(--color-accent);
	}

	.new-file {
		padding: 0 12px 8px;
	}

	.new-file-input {
		width: 100%;
		box-sizing: border-box;
		padding: 5px 8px;
		font-size: 0.75rem;
		font-family: var(--font-mono, monospace);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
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


	.loading-text {
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
		font-style: italic;
		opacity: 0.6;
	}

	/* Responsive */
	@container tofu (max-width: 900px) {
		.left-panel {
			width: 200px;
			min-width: 200px;
		}

		.tab {
			padding: 8px 10px;
			font-size: 0.75rem;
		}

		.run-bar {
			padding: 8px 12px;
		}

		.output-area,
		.tab-content {
			padding: 12px;
		}
	}

	@container tofu (max-width: 640px) {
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
			padding: 8px 8px;
			font-size: 0.6875rem;
		}

		.acts {
			margin-left: 0;
		}

		.output-area,
		.tab-content {
			padding: 8px;
		}
	}
</style>
