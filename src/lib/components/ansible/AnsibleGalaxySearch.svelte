<script lang="ts">
	/**
	 * Search Ansible Galaxy for roles and collections, install one with a
	 * click, and (by default) list it in the project's requirements.yml so
	 * the project records what it needs.
	 */
	import { openUrl } from '@tauri-apps/plugin-opener';
	import { t } from '#lib/state/i18n.svelte.js';
	import {
		getActiveProject, getProjectFiles, isCommandRunning, loadCollections, loadRoles, refreshFiles, refreshSync, runCommand
	} from '#lib/state/ansible.svelte.js';
	import { ansibleGalaxySearch, ansibleReadFile, ansibleWriteFile, type AnsibleExecutionTarget, type GalaxyItem } from '#lib/ipc/ansible.js';
	import { addRequirement, REQUIREMENTS_FILE } from '#lib/ansible/requirements.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		target: AnsibleExecutionTarget | null;
	}

	let { target }: Props = $props();

	let kind = $state<'role' | 'collection'>('collection');
	let query = $state('');
	let results = $state<GalaxyItem[] | null>(null);
	let searching = $state(false);
	let error = $state<string | null>(null);
	let addToRequirements = $state(true);
	let running = $derived(isCommandRunning());
	let searched = '';

	async function search() {
		const q = query.trim();
		if (!q) return;
		searching = true;
		error = null;
		searched = `${kind}:${q}`;
		try {
			results = await ansibleGalaxySearch(kind, q);
		} catch (e) {
			error = String(e);
			results = null;
		} finally {
			searching = false;
		}
	}

	function setKind(k: typeof kind) {
		kind = k;
		if (query.trim() && searched !== `${k}:${query.trim()}`) void search();
	}

	async function record(item: GalaxyItem) {
		const project = getActiveProject();
		if (!project) return;
		const exists = getProjectFiles().includes(REQUIREMENTS_FILE);
		const text = exists ? await ansibleReadFile(project.id, REQUIREMENTS_FILE) : '';
		const next = addRequirement(text, kind === 'role' ? 'roles' : 'collections', item.fqn);
		if (next === text) return;
		await ansibleWriteFile(project.id, REQUIREMENTS_FILE, next);
		await refreshFiles();
		void refreshSync();
	}

	async function install(item: GalaxyItem) {
		const project = getActiveProject();
		if (!project || !target) return;
		if (addToRequirements) {
			try {
				await record(item);
			} catch (e) {
				addToast(t('ansible.galaxy_requirements_failed', { error: String(e) }), 'warning');
			}
		}
		await runCommand({
			projectId: project.id,
			command: kind === 'role' ? 'galaxyRoleInstall' : 'galaxyCollectionInstall',
			target,
			...(kind === 'role' ? { roleName: item.fqn } : { collectionName: item.fqn }),
			extraArgs: []
		});
		if (kind === 'role') await loadRoles();
		else await loadCollections();
	}

	function count(n: number | null): string {
		if (n == null) return '';
		if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
		if (n >= 1_000) return `${Math.round(n / 1_000)}k`;
		return String(n);
	}
</script>

<div class="galaxy">
	<form class="search-row" onsubmit={(e) => { e.preventDefault(); void search(); }}>
		<div class="segmented" role="tablist">
			<button type="button" role="tab" class:active={kind === 'collection'} aria-selected={kind === 'collection'} onclick={() => setKind('collection')}>{t('ansible.collections_title')}</button>
			<button type="button" role="tab" class:active={kind === 'role'} aria-selected={kind === 'role'} onclick={() => setKind('role')}>{t('ansible.roles_title')}</button>
		</div>
		<input class="field-input" type="search" bind:value={query} placeholder={t('ansible.galaxy_placeholder')} spellcheck="false" aria-label={t('ansible.galaxy_search')} />
		<Button variant="primary" size="sm" type="submit" disabled={searching || !query.trim()}>{searching ? t('common.loading') : t('ansible.galaxy_search')}</Button>
	</form>
	<label class="req">
		<input type="checkbox" bind:checked={addToRequirements} />
		{t('ansible.galaxy_add_requirements')}
	</label>

	{#if error}
		<p class="error">{error}</p>
	{:else if results && results.length === 0}
		<p class="muted">{t('select.no_matches')}</p>
	{:else if results}
		<ul class="results">
			{#each results as item (item.fqn)}
				<li class="result">
					<div class="main">
						<div class="title">
							<span class="fqn">{item.fqn}</span>
							{#if item.version}<span class="meta">{item.version}</span>{/if}
							{#if item.downloads != null}<span class="meta" title={t('ansible.galaxy_downloads')}>↓ {count(item.downloads)}</span>{/if}
							{#if item.signed}<span class="badge">{t('ansible.galaxy_signed')}</span>{/if}
						</div>
						{#if item.description}<p class="desc">{item.description}</p>{/if}
					</div>
					<Button variant="ghost" size="sm" onclick={() => void openUrl(item.url)}>Galaxy ↗</Button>
					<Button variant="secondary" size="sm" disabled={running || !target} onclick={() => install(item)}>{t('ansible.galaxy_install')}</Button>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="muted">{t('ansible.galaxy_hint')}</p>
	{/if}
</div>

<style>
	.galaxy {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.search-row {
		display: flex;
		gap: 8px;
		align-items: center;
	}

	.segmented {
		display: inline-flex;
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		overflow: hidden;
		flex-shrink: 0;
	}

	.segmented button {
		padding: 6px 10px;
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		font-size: 0.75rem;
		font-family: inherit;
		cursor: pointer;
	}

	.segmented button.active {
		background: var(--color-accent);
		color: #fff;
	}

	.field-input {
		flex: 1;
		min-width: 0;
		padding: 7px 10px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
		font-family: inherit;
	}

	.field-input:focus {
		outline: none;
		border-color: var(--color-accent);
	}

	.req {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.results {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		max-height: 420px;
		overflow-y: auto;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-btn);
	}

	.result {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 10px;
		border-bottom: 1px solid var(--color-border);
	}

	.result:last-child {
		border-bottom: none;
	}

	.main {
		flex: 1;
		min-width: 0;
	}

	.title {
		display: flex;
		align-items: baseline;
		gap: 8px;
		flex-wrap: wrap;
	}

	.fqn {
		font-family: var(--font-mono, monospace);
		font-size: 0.8125rem;
		color: var(--color-text-primary);
	}

	.meta {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	.badge {
		font-size: 0.625rem;
		padding: 1px 6px;
		border-radius: 999px;
		border: 1px solid var(--color-success, #22c55e);
		color: var(--color-success, #22c55e);
	}

	.desc {
		margin: 2px 0 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.muted {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-text-secondary);
	}

	.error {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-danger, #ef4444);
	}
</style>
