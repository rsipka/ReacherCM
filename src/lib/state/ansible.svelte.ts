import { devopsDeviceFolder, type RunServer } from '#lib/ipc/devops-server.js';
import { projectGeneration, projectSummary, type ProjectSummary } from '#lib/ipc/devops-projects.js';
import type {
	AnsibleProject,
	AnsibleRole,
	AnsibleCollection
} from '#lib/ipc/ansible.js';
import { ansibleEngines, ansibleRemoteEngine, type AnsibleEngineInfo } from '#lib/ipc/ansible.js';
import { splitLines } from '#lib/tofu/ui-json.js';
import { parseAnsibleLine, applyAnsibleEvent, emptyAnsibleRun, type AnsibleRunView } from '#lib/ansible/recap.js';
import {
	ansibleListProjects,
	ansibleCreateProject,
	ansibleDeleteProject,
	ansibleOpenProject,
	ansibleRunCommand,
	ansibleListFiles,
	ansibleUpdateInventory,
	ansibleUpdateSettings,
	type AnsibleLogin,
	type VaultPasswordSetting,
	ansibleListRoles,
	ansibleListCollections,
	ansibleSyncStatus,
	ansibleSyncSave,
	ansibleSyncGet,
	ansibleSetProjectDir,
	ansibleSetRunServer,
	ansibleSyncVaultNow,
	type AnsibleSyncReport,
	type AnsibleCommandRequest,
	type AnsibleCommandEvent,
	type AnsibleExecutionTarget
} from '#lib/ipc/ansible.js';
import { toolchainCheck, type ToolStatus } from '#lib/ipc/toolchain.js';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

// --- State ---
let activeProject = $state<AnsibleProject | undefined>();
let projects = $state<ProjectSummary[]>([]);
let activeProjectId = $derived(activeProject?.id ?? null);
let toolStatus = $state<ToolStatus | null>(null);
let toolChecking = $state(false);
let commandRunning = $state(false);
let commandOutput = $state<Array<{ stream: string; line: string }>>([]);
let currentRunId = $state<string | null>(null);
// The run, folded from its output lines as they arrive. See ansible/recap.
let runView = $state<AnsibleRunView>(emptyAnsibleRun());
let runExitCode = $state<number | null>(null);
let projectFiles = $state<string[]>([]);
let roles = $state<AnsibleRole[]>([]);
let collections = $state<AnsibleCollection[]>([]);
let rolesLoading = $state(false);
let collectionsLoading = $state(false);
// Four tabs. Roles and collections are dependencies; ad hoc is an action.
export type AnsibleTab = 'playbooks' | 'inventory' | 'logins' | 'dependencies' | 'vault' | 'sync';
let workspaceTab = $state<AnsibleTab>('playbooks');

// --- Getters ---
export function getProjects(): ProjectSummary[] {
	return projects;
}

export function getActiveProjectId(): string | null {
	return activeProjectId;
}

export function getActiveProject(): AnsibleProject | undefined {
	return activeProject;
}

export function getToolStatus(): ToolStatus | null {
	return toolStatus;
}

export function isToolInstalled(): boolean {
	return toolStatus?.installed ?? false;
}

export function isToolChecking(): boolean {
	return toolChecking;
}

export function isLocalUnsupported(): boolean {
	return toolStatus?.localUnsupported ?? false;
}

export function isWsl(): boolean {
	return toolStatus?.wsl ?? false;
}

export function getToolVersion(): string | null {
	return toolStatus?.version ?? null;
}

export function isCommandRunning(): boolean {
	return commandRunning;
}

export function getCommandOutput(): Array<{ stream: string; line: string }> {
	return commandOutput;
}

export function getRunView(): AnsibleRunView {
	return runView;
}

export function getRunExitCode(): number | null {
	return runExitCode;
}

export function getCurrentRunId(): string | null {
	return currentRunId;
}

export function getProjectFiles(): string[] {
	return projectFiles;
}

export function getRoles(): AnsibleRole[] {
	return roles;
}

export function getCollections(): AnsibleCollection[] {
	return collections;
}

export function isRolesLoading(): boolean {
	return rolesLoading;
}

export function isCollectionsLoading(): boolean {
	return collectionsLoading;
}

export function getWorkspaceTab(): AnsibleTab {
	return workspaceTab;
}

// --- Actions ---
export function setWorkspaceTab(tab: AnsibleTab): void {
	workspaceTab = tab;
}

export async function checkTool(): Promise<void> {
	toolChecking = true;
	try {
		toolStatus = await toolchainCheck('ansible');
	} finally {
		toolChecking = false;
	}
}

export async function loadProjects(): Promise<void> {
	try {
		projects = await ansibleListProjects();
	} catch {
		projects = [];
	}
}

export async function createProject(
	name: string,
	path: string,
	description: string
): Promise<AnsibleProject> {
	const project = await ansibleCreateProject(name, path, description);
	projects = [...projects, projectSummary(project)];
	return project;
}

export async function deleteProject(projectId: string): Promise<void> {
	await ansibleDeleteProject(projectId);
	projects = projects.filter((p) => p.id !== projectId);
	if (activeProjectId === projectId) {
		activeProject = undefined;

		projectFiles = [];
	}
}

export async function openProject(projectId: string): Promise<void> {
	const project = await ansibleOpenProject(projectId);
	activeProject = project;

	projects = projects.map((p) => (p.id === project.id ? projectSummary(project) : p));
	await refreshFiles();
}

export function forgetProjects(): void {
	projects = [];
	closeProject();
}

export function closeProject(): void {
	activeProject = undefined;

	projectFiles = [];
	commandOutput = [];
	runView = emptyAnsibleRun();
	runExitCode = null;
	currentRunId = null;
	commandRunning = false;
	workspaceTab = 'playbooks';
	inventoryDirty = false;
	syncReport = null;
	syncError = null;
	roles = [];
	collections = [];
	rolesLoading = false;
	collectionsLoading = false;
}

export async function refreshFiles(): Promise<void> {
	if (!activeProjectId) return;
	try {
		projectFiles = await ansibleListFiles(activeProjectId);
	} catch {
		projectFiles = [];
	}
}

function updateLocalProject(updated: AnsibleProject): void {
	if (activeProjectId === updated.id) activeProject = updated;
	projects = projects.map((p) => (p.id === updated.id ? projectSummary(updated) : p));
}

/** Empty the host list earlier versions kept in the app, once it is in a file. */
export async function clearLegacyInventory(): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	const updated = await ansibleUpdateInventory(project.id, [], []);
	updateLocalProject(updated);
}

/** Save the project's logins and Ansible Vault password setting. */
export async function saveProjectSettings(logins: AnsibleLogin[], vault: VaultPasswordSetting): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	const updated = await ansibleUpdateSettings(project.id, logins, vault);
	updateLocalProject(updated);
}

// Unsaved edits in the inventory editor, so leaving it can ask first.
let inventoryDirty = $state(false);

export function isInventoryDirty(): boolean {
	return inventoryDirty;
}

export function setInventoryDirty(dirty: boolean): void {
	inventoryDirty = dirty;
}

export async function runCommand(request: AnsibleCommandRequest): Promise<string> {
	commandRunning = true;
	commandOutput = [];
	runView = emptyAnsibleRun();
	runExitCode = null;

	const generation = projectGeneration();
	const runId = await ansibleRunCommand(request);
	currentRunId = runId;

	const eventName = `ansible-output-${runId}`;
	let unlisten: UnlistenFn | null = null;

	// Local runs arrive a line at a time; remote runs arrive as whatever the
	// SSH channel had, which can end mid-line. One splitter serves both.
	let carry = '';
	unlisten = await listen<AnsibleCommandEvent & { data?: string }>(eventName, (event) => {
		if (generation !== projectGeneration()) {
			unlisten?.();
			return;
		}
		const data = event.payload;
		const take = (stream: string, line: string) => {
			commandOutput = [...commandOutput, { stream, line }];
			if (stream !== 'stdout') return;
			const e = parseAnsibleLine(line);
			if (e) runView = applyAnsibleEvent(runView, e);
		};
		if (typeof data.line === 'string') {
			take(data.stream, data.line);
		} else if (typeof data.data === 'string') {
			const split = splitLines(carry, data.data);
			carry = split.carry;
			for (const line of split.lines) take(data.stream, line);
		}

		if (data.done) {
			if (carry) {
				take('stdout', carry);
				carry = '';
			}
			runExitCode = data.exitCode ?? null;
			commandRunning = false;
			if (unlisten) {
				unlisten();
				unlisten = null;
			}
			refreshFiles();
		}
	});

	return runId;
}

export async function loadRoles(): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	rolesLoading = true;
	try {
		roles = await ansibleListRoles(project.id);
	} catch {
		roles = [];
	} finally {
		rolesLoading = false;
	}
}

export async function loadCollections(): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	collectionsLoading = true;
	try {
		collections = await ansibleListCollections(project.id);
	} catch {
		collections = [];
	} finally {
		collectionsLoading = false;
	}
}

export function clearOutput(): void {
	commandOutput = [];
	runView = emptyAnsibleRun();
	runExitCode = null;
}

// ==================== ENGINES ====================

let engines = $state<AnsibleEngineInfo[]>([]);
let enginesLoaded = $state(false);
let remoteEngines = $state<Record<string, AnsibleEngineInfo>>({});
// The setup screen stepped past by choice: projects can be written now and
// run later on a remote host or in a container. Session-only, on purpose.
let setupSkipped = $state(false);

export function getEngines(): AnsibleEngineInfo[] {
	return engines;
}

export function getRemoteEngine(connectionId: string): AnsibleEngineInfo | null {
	return remoteEngines[connectionId] ?? null;
}

export function areEnginesLoaded(): boolean {
	return enginesLoaded;
}

/// True when something on this machine can run a playbook right now.
export function hasLocalEngine(): boolean {
	return engines.some((e) => e.available);
}

export function isSetupSkipped(): boolean {
	return setupSkipped;
}

export function skipToolchainSetup(): void {
	setupSkipped = true;
}

export async function loadEngines(): Promise<void> {
	try {
		engines = await ansibleEngines();
	} catch {
		engines = [];
	} finally {
		enginesLoaded = true;
	}
}

export async function checkRemoteEngine(connectionId: string): Promise<void> {
	try {
		const info = await ansibleRemoteEngine(connectionId);
		remoteEngines = { ...remoteEngines, [connectionId]: info };
	} catch (e) {
		remoteEngines = {
			...remoteEngines,
			[connectionId]: { kind: 'remote', available: false, version: null, reason: String(e), unofficial: false, detail: null }
		};
	}
}

// ==================== FILES IN THE VAULT ====================
// The project's files are kept in the vault so the project opens on another
// computer. Nothing moves by itself: the person saves to the vault or gets
// from it, and this says what is different.

let syncReport = $state<AnsibleSyncReport | null>(null);
let syncBusy = $state(false);
let syncError = $state<string | null>(null);

export function getSyncReport(): AnsibleSyncReport | null {
	return syncReport;
}

export function isSyncBusy(): boolean {
	return syncBusy;
}

export function getSyncError(): string | null {
	return syncError;
}

/** Counts for the tab badge. */
export function syncCounts(): { outgoing: number; incoming: number; conflict: number } {
	const files = syncReport?.files ?? [];
	return {
		outgoing: files.filter((f) => f.state === 'outgoing').length,
		incoming: files.filter((f) => f.state === 'incoming').length,
		conflict: files.filter((f) => f.state === 'conflict').length
	};
}

export async function refreshSync(): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	const generation = projectGeneration();
	try {
		const report = await ansibleSyncStatus(project.id);
		if (generation !== projectGeneration() || getActiveProject()?.id !== project.id) return;
		syncReport = report;
		syncError = null;
	} catch (e) {
		syncError = String(e);
	}
}

async function syncAction(run: (projectId: string) => Promise<unknown>): Promise<void> {
	const project = getActiveProject();
	if (!project || syncBusy) return;
	syncBusy = true;
	syncError = null;
	try {
		await run(project.id);
	} catch (e) {
		syncError = String(e);
	} finally {
		syncBusy = false;
	}
	await refreshFiles();
	await refreshSync();
}

/** Save this folder's changes (or only `paths`) to the vault. */
export function saveToVault(paths?: string[]): Promise<void> {
	return syncAction((id) => ansibleSyncSave(id, paths));
}

/** Bring the vault's changes (or only `paths`) into this folder. */
export function getFromVault(paths?: string[]): Promise<void> {
	return syncAction((id) => ansibleSyncGet(id, paths));
}

/** Sync the vault with other devices, then compare again. */
export function syncVaultNow(): Promise<void> {
	return syncAction(() => ansibleSyncVaultNow());
}

/** Put this project in a folder on this computer (for one made elsewhere). */
export async function setProjectDir(dir: string): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	await syncAction((id) => ansibleSetProjectDir(id, dir));
	if (activeProject?.id === project.id) activeProject = { ...activeProject, path: dir };
}

// ==================== RUNS ON A SERVER ====================

/** Choose the server the project runs on; null for none. */
export async function setRunServer(server: RunServer | null): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	updateLocalProject(await ansibleSetRunServer(project.id, server));
}

/**
 * Keep the project's files in the app's own storage on this device (a
 * phone or tablet, where no other folder can be chosen), and get them from
 * the vault.
 */
export async function keepOnDevice(): Promise<void> {
	const project = getActiveProject();
	if (!project) return;
	await setProjectDir(await devopsDeviceFolder('ansible', project.id));
	await getFromVault();
}

