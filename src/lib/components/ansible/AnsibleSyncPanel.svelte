<!--
	The Ansible project's files in the vault; see ProjectSyncPanel.
-->
<script lang="ts">
	import {
		getActiveProject,
		getSyncReport,
		getSyncError,
		isSyncBusy,
		refreshSync,
		saveToVault,
		getFromVault,
		syncVaultNow,
		setProjectDir
	} from '#lib/state/ansible.svelte.js';
	import { ansibleSyncDiff } from '#lib/ipc/ansible.js';
	import ProjectSyncPanel, { type ProjectSyncApi } from '#lib/components/devops/ProjectSyncPanel.svelte';

	const api: ProjectSyncApi = {
		projectId: () => getActiveProject()?.id ?? null,
		report: getSyncReport,
		busy: isSyncBusy,
		error: getSyncError,
		refresh: refreshSync,
		save: saveToVault,
		get: getFromVault,
		vaultNow: syncVaultNow,
		setDir: setProjectDir,
		diff: ansibleSyncDiff
	};
</script>

<ProjectSyncPanel {api} />
