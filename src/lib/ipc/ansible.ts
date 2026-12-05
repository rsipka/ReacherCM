import type { RunServer } from './devops-server.js';
import { invokeProject as invoke, type ProjectSummary } from './devops-projects.js';

export interface AnsibleProject extends ProjectSummary {
	inventoryHosts: AnsibleInventoryHost[];
	inventoryGroups: AnsibleInventoryGroup[];
	vaultPassword: string | null;
	/** Saved credentials that log in to the inventory's hosts. */
	logins?: AnsibleLogin[];
	/** The saved credential holding the Ansible Vault password. */
	vaultPasswordCredential?: string | null;
	/** Where runs go when not on this computer. */
	runServer?: RunServer | null;
}

export type AnsibleLoginTarget = 'all' | 'group' | 'host';

/** This saved credential logs in to this host, group or all hosts. */
export interface AnsibleLogin {
	target: AnsibleLoginTarget;
	/** Host or group name; empty for all hosts. */
	name: string;
	credentialId: string;
	/** Also give the password to become (sudo). */
	becomePassword: boolean;
}

/** Where the Ansible Vault password comes from. `typed` with a null
 *  password keeps the one already saved. */
export type VaultPasswordSetting =
	| { mode: 'none' }
	| { mode: 'credential'; credentialId: string }
	| { mode: 'typed'; password: string | null };

export async function ansibleUpdateSettings(
	projectId: string,
	logins: AnsibleLogin[],
	vault: VaultPasswordSetting
): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_update_settings', { projectId, logins, vault });
}

export interface AnsibleInventoryHost {
	name: string;
	ansibleHost: string | null;
	ansiblePort: number | null;
	ansibleUser: string | null;
	groups: string[];
	variables: Record<string, string>;
}

export interface AnsibleInventoryGroup {
	name: string;
	variables: Record<string, string>;
	children: string[];
}

export interface AnsibleCommandEvent {
	runId: string;
	stream: 'stdout' | 'stderr' | 'system';
	line: string;
	done: boolean;
	exitCode: number | null;
}

export type AnsibleCommand =
	| 'playbook'
	| 'adHoc'
	| 'galaxyRoleInstall'
	| 'galaxyRoleList'
	| 'galaxyRoleRemove'
	| 'galaxyCollectionInstall'
	| 'galaxyCollectionList'
	| 'vaultEncrypt'
	| 'vaultDecrypt'
	| 'vaultView'
	| 'inventory'
	| 'syntaxCheck';

export interface AnsibleExecutionTarget {
	/** server: the project's own server (`runServer`). */
	type: 'local' | 'wsl' | 'container' | 'ssh' | 'server';
	connectionId?: string;
}

/** One place Ansible can run, and whether it can right now. */
export interface AnsibleEngineInfo {
	kind: 'native' | 'wsl' | 'container' | 'remote';
	available: boolean;
	version: string | null;
	reason: string | null;
	unofficial: boolean;
	detail: string | null;
}

export async function ansibleEngines(): Promise<AnsibleEngineInfo[]> {
	return invoke<AnsibleEngineInfo[]>('ansible_engines');
}

export async function ansibleRemoteEngine(connectionId: string): Promise<AnsibleEngineInfo> {
	return invoke<AnsibleEngineInfo>('ansible_remote_engine', { connectionId });
}

export interface AnsibleCommandRequest {
	projectId: string;
	command: AnsibleCommand;
	target: AnsibleExecutionTarget;
	playbook?: string | null;
	inventoryFile?: string | null;
	moduleName?: string | null;
	moduleArgs?: string | null;
	hostPattern?: string | null;
	roleName?: string | null;
	collectionName?: string | null;
	vaultFile?: string | null;
	extraArgs?: string[];
}

export interface AnsibleRole {
	name: string;
	version: string | null;
}

export interface AnsibleCollection {
	name: string;
	version: string | null;
}

/** Choose the server the project runs on; null for none. */
export async function ansibleSetRunServer(projectId: string, server: RunServer | null): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_set_run_server', { projectId, server });
}

export async function ansibleSetProjectTags(projectId: string, tags: string[]): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_set_project_tags', { projectId, tags });
}

export async function ansibleListProjects(): Promise<ProjectSummary[]> {
	return invoke<ProjectSummary[]>('ansible_list_projects');
}

export async function ansibleCreateProject(
	name: string,
	path: string,
	description: string
): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_create_project', { name, path, description });
}

export async function ansibleDeleteProject(projectId: string): Promise<void> {
	return invoke<void>('ansible_delete_project', { projectId });
}

export async function ansibleOpenProject(projectId: string): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_open_project', { projectId });
}

export async function ansibleUpdateInventory(
	projectId: string,
	hosts: AnsibleInventoryHost[],
	groups: AnsibleInventoryGroup[]
): Promise<AnsibleProject> {
	return invoke<AnsibleProject>('ansible_update_inventory', { projectId, hosts, groups });
}

export async function ansibleListFiles(projectId: string): Promise<string[]> {
	return invoke<string[]>('ansible_list_files', { projectId });
}

export async function ansibleReadFile(projectId: string, filename: string): Promise<string> {
	return invoke<string>('ansible_read_file', { projectId, filename });
}

export async function ansibleWriteFile(
	projectId: string,
	filename: string,
	content: string
): Promise<void> {
	return invoke<void>('ansible_write_file', { projectId, filename, content });
}

export async function ansibleRunCommand(request: AnsibleCommandRequest): Promise<string> {
	return invoke<string>('ansible_run_command', { request });
}

export async function ansibleListRoles(projectId: string): Promise<AnsibleRole[]> {
	return invoke<AnsibleRole[]>('ansible_list_roles', { projectId });
}

export async function ansibleListCollections(projectId: string): Promise<AnsibleCollection[]> {
	return invoke<AnsibleCollection[]>('ansible_list_collections', { projectId });
}

export async function ansibleVaultView(projectId: string, vaultFile: string): Promise<string> {
	return invoke<string>('ansible_vault_view', { projectId, vaultFile });
}

// ---- Project files in the vault ----------------------------------------------

export type SyncFileState = 'same' | 'outgoing' | 'incoming' | 'conflict';
export type SyncChange = 'added' | 'modified' | 'deleted';

export interface SyncFileStatus {
	path: string;
	state: SyncFileState;
	localChange: SyncChange | null;
	remoteChange: SyncChange | null;
	savedAt: string | null;
	savedFrom: string | null;
}

export interface AnsibleSyncReport {
	dir: string;
	dirExists: boolean;
	files: SyncFileStatus[];
	skipped: string[];
	inVault: boolean;
	vaultSync: { enabled: boolean; lastSync: number | null; pending: number; lastError: string | null };
}

export async function ansibleSyncStatus(projectId: string): Promise<AnsibleSyncReport> {
	return invoke<AnsibleSyncReport>('ansible_sync_status', { projectId });
}

/** Save this folder's version to the vault: the named files, or every local change. */
export async function ansibleSyncSave(projectId: string, paths?: string[]): Promise<number> {
	return invoke<number>('ansible_sync_save', { projectId, paths: paths ?? null });
}

/** Write the vault's version here: the named files, or every change from the vault. */
export async function ansibleSyncGet(projectId: string, paths?: string[]): Promise<number> {
	return invoke<number>('ansible_sync_get', { projectId, paths: paths ?? null });
}

export async function ansibleSyncDiff(projectId: string, path: string): Promise<{ local: string | null; remote: string | null }> {
	return invoke('ansible_sync_diff', { projectId, path });
}

export async function ansibleSetProjectDir(projectId: string, dir: string): Promise<void> {
	return invoke<void>('ansible_set_project_dir', { projectId, dir });
}

export async function ansibleSyncVaultNow(): Promise<void> {
	return invoke<void>('ansible_sync_vault_now');
}

/** What an import brought in, as paths in the project. */
export interface AnsibleImportReport {
	copied: string[];
	/** Left out: the project already has a file there. */
	existing: string[];
}

/** Copy files or folders from this computer into the project (`into`: a folder in it, '' for the top). */
export async function ansibleImportPaths(projectId: string, paths: string[], into: string): Promise<AnsibleImportReport> {
	return invoke<AnsibleImportReport>('ansible_import_paths', { projectId, paths, into });
}

/** Copy a Git repository's files (no history) into the project. */
export async function ansibleImportGit(projectId: string, url: string, branch: string | null, into: string): Promise<AnsibleImportReport> {
	return invoke<AnsibleImportReport>('ansible_import_git', { projectId, url, branch, into });
}

/** A role or collection on Ansible Galaxy. */
export interface GalaxyItem {
	/** `namespace.name`, as ansible-galaxy installs it. */
	fqn: string;
	description: string;
	version: string | null;
	downloads: number | null;
	signed: boolean;
	url: string;
}

export async function ansibleGalaxySearch(kind: 'role' | 'collection', query: string): Promise<GalaxyItem[]> {
	return invoke<GalaxyItem[]>('ansible_galaxy_search', { kind, query });
}
