<script lang="ts">
	/**
	 * The "+" beside the project's file list: a new playbook from a starter,
	 * a new file of any kind, or files brought in from this computer or from
	 * a Git repository. Nothing in the project is overwritten.
	 */
	import { open } from '@tauri-apps/plugin-dialog';
	import { t } from '#lib/state/i18n.svelte.js';
	import { getActiveProject, getProjectFiles, refreshFiles, refreshSync } from '#lib/state/ansible.svelte.js';
	import { ansibleImportGit, ansibleImportPaths, ansibleWriteFile, type AnsibleImportReport } from '#lib/ipc/ansible.js';
	import { PLAYBOOK_TEMPLATES, playbookFileName, playbookTemplate, repoFolder, type PlaybookTemplateId } from '#lib/ansible/templates.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import DbMenu, { type MenuItem } from '#lib/components/db/DbMenu.svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import Input from '#lib/components/shared/Input.svelte';

	interface Props {
		/** Open a file the dialog made. */
		onopen: (path: string) => void;
	}

	let { onopen }: Props = $props();

	let menu = $state<{ x: number; y: number } | null>(null);
	let dialog = $state<'playbook' | 'file' | 'local' | 'git' | null>(null);
	let busy = $state(false);
	let error = $state<string | null>(null);

	// New playbook / new file
	let name = $state('');
	let template = $state<PlaybookTemplateId>('ping');
	// Import
	let into = $state('');
	let picked = $state<string[]>([]);
	let url = $state('');
	let branch = $state('');
	let intoTouched = false;

	const items: MenuItem[] = [
		{ label: t('ansible.add_playbook'), action: () => start('playbook') },
		{ label: t('ansible.add_file'), action: () => start('file') },
		{ separator: true, label: '' },
		{ label: t('ansible.import_local'), action: () => start('local') },
		{ label: t('ansible.import_git'), action: () => start('git') }
	];

	function showMenu(e: MouseEvent) {
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		menu = { x: r.left, y: r.bottom + 4 };
	}

	function start(kind: NonNullable<typeof dialog>) {
		menu = null;
		error = null;
		name = kind === 'playbook' ? 'site.yml' : '';
		template = 'ping';
		into = '';
		picked = [];
		url = '';
		branch = '';
		intoTouched = false;
		dialog = kind;
	}

	function target(): string {
		return dialog === 'playbook' ? playbookFileName(name) : name.trim().replace(/^\/+/, '');
	}

	function pathProblem(path: string): string | null {
		if (!path) return t('ansible.add_need_name');
		if (path.startsWith('/') || path.split('/').some((p) => p === '..' || p === '')) return t('ansible.inv_new_bad_path');
		if (getProjectFiles().includes(path)) return t('ansible.inv_new_exists');
		return null;
	}

	async function create() {
		const project = getActiveProject();
		if (!project) return;
		const path = target();
		error = pathProblem(path);
		if (error) return;
		const stem = path.split('/').pop()!.replace(/\.ya?ml$/i, '').replace(/[-_]+/g, ' ');
		const content = dialog === 'playbook' ? playbookTemplate(template, stem.charAt(0).toUpperCase() + stem.slice(1)) : '';
		busy = true;
		try {
			await ansibleWriteFile(project.id, path, content);
			await refreshFiles();
			void refreshSync();
			dialog = null;
			onopen(path);
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}

	async function pick(directory: boolean) {
		const chosen = await open({ directory, multiple: true });
		if (!chosen) return;
		const list = Array.isArray(chosen) ? chosen : [chosen];
		picked = [...new Set([...picked, ...list.map(String)])];
	}

	function onUrl() {
		if (!intoTouched) into = repoFolder(url);
	}

	function done(report: AnsibleImportReport) {
		const msg = report.existing.length
			? t('ansible.import_done_some', { count: report.copied.length, kept: report.existing.length })
			: t('ansible.import_done', { count: report.copied.length });
		addToast(msg, report.copied.length ? 'success' : 'warning');
	}

	async function runImport() {
		const project = getActiveProject();
		if (!project) return;
		const folder = into.trim().replace(/^\/+|\/+$/g, '');
		if (folder && (folder.split('/').some((p) => p === '..' || p === ''))) {
			error = t('ansible.inv_new_bad_path');
			return;
		}
		if (dialog === 'local' && picked.length === 0) {
			error = t('ansible.import_pick_first');
			return;
		}
		if (dialog === 'git' && !url.trim()) {
			error = t('ansible.import_git_need_url');
			return;
		}
		busy = true;
		error = null;
		try {
			const report =
				dialog === 'git'
					? await ansibleImportGit(project.id, url.trim(), branch.trim() || null, folder)
					: await ansibleImportPaths(project.id, picked, folder);
			await refreshFiles();
			void refreshSync();
			dialog = null;
			done(report);
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}

	function baseName(p: string): string {
		return p.split(/[\\/]/).filter(Boolean).pop() ?? p;
	}
</script>

<button type="button" class="add-btn" title={t('ansible.add_files_title')} aria-label={t('ansible.add_files_title')} onclick={showMenu}>
	<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true">
		<path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
	</svg>
</button>

{#if menu}
	<DbMenu x={menu.x} y={menu.y} {items} onclose={() => (menu = null)} />
{/if}

<Modal open={dialog === 'playbook' || dialog === 'file'} onclose={() => (dialog = null)} title={dialog === 'playbook' ? t('ansible.add_playbook') : t('ansible.add_file')} maxWidth="480px">
	<div class="form">
		<Input bind:value={name} label={t('ansible.inv_new_name')} placeholder={dialog === 'playbook' ? 'site.yml' : 'group_vars/all.yml'} autocomplete="off" spellcheck={false} />
		{#if dialog === 'playbook'}
			<label class="field">
				<span class="field-label">{t('ansible.add_template')}</span>
				<select class="field-input" bind:value={template}>
					{#each PLAYBOOK_TEMPLATES as id (id)}
						<option value={id}>{t(`ansible.template_${id}`)}</option>
					{/each}
				</select>
			</label>
		{/if}
		<p class="hint" class:error={!!error}>{error ?? (dialog === 'playbook' ? t('ansible.add_playbook_hint') : t('ansible.add_file_hint'))}</p>
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (dialog = null)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={busy} onclick={create}>{t('ansible.add_create')}</Button>
	{/snippet}
</Modal>

<Modal open={dialog === 'local' || dialog === 'git'} onclose={() => (dialog = null)} title={dialog === 'git' ? t('ansible.import_git') : t('ansible.import_local')} maxWidth="520px">
	<div class="form">
		{#if dialog === 'local'}
			<div class="pick-row">
				<Button variant="secondary" size="sm" disabled={busy} onclick={() => pick(false)}>{t('ansible.import_pick_files')}</Button>
				<Button variant="secondary" size="sm" disabled={busy} onclick={() => pick(true)}>{t('ansible.import_pick_folder')}</Button>
			</div>
			{#if picked.length > 0}
				<ul class="picked">
					{#each picked as p (p)}
						<li title={p}>{baseName(p)} <button type="button" class="x" aria-label={t('common.delete')} onclick={() => (picked = picked.filter((x) => x !== p))}>×</button></li>
					{/each}
				</ul>
			{/if}
		{:else}
			<Input bind:value={url} oninput={onUrl} label={t('ansible.import_git_url')} placeholder="https://github.com/example/ansible-playbooks.git" autocomplete="off" spellcheck={false} />
			<Input bind:value={branch} label={t('ansible.import_git_branch')} placeholder="main" autocomplete="off" spellcheck={false} />
		{/if}
		<Input bind:value={into} oninput={() => (intoTouched = true)} label={t('ansible.import_into')} placeholder={t('ansible.import_into_top')} autocomplete="off" spellcheck={false} />
		<p class="hint" class:error={!!error}>{error ?? (dialog === 'git' ? t('ansible.import_git_hint') : t('ansible.import_local_hint'))}</p>
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (dialog = null)}>{t('common.cancel')}</Button>
		<Button variant="primary" disabled={busy} onclick={runImport}>{busy ? t('common.loading') : t('ansible.import_run')}</Button>
	{/snippet}
</Modal>

<style>
	.add-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 22px;
		height: 22px;
		border: none;
		border-radius: 6px;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.add-btn:hover {
		background: var(--color-bg-hover, rgba(127, 127, 127, 0.15));
		color: var(--color-text-primary);
	}

	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.field-label {
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.field-input {
		padding: 8px 10px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border-strong);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
		font-family: inherit;
	}

	.hint {
		margin: 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.hint.error {
		color: var(--color-danger, #ef4444);
	}

	.pick-row {
		display: flex;
		gap: 8px;
	}

	.picked {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.picked li {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		padding: 2px 4px 2px 8px;
		border: 1px solid var(--color-border-strong);
		border-radius: 999px;
		font-size: 0.75rem;
		color: var(--color-text-primary);
	}

	.x {
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		font-size: 0.875rem;
		line-height: 1;
	}
</style>
