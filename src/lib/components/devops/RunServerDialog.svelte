<!--
	The server a DevOps project runs on: one of the saved SSH sessions, and
	a folder there. The app connects with that session's own login and
	route when a run needs it, copies the project's files into the folder
	and runs the program there. "Check" connects now and says which of the
	programs the server has, so a missing install shows before the first run.
-->
<script lang="ts">
	import { untrack } from 'svelte';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { sessionList, sessionKind, type SessionConfig } from '#lib/ipc/sessions.js';
	import { devopsServerCheck, type RunServer, type ServerTool, type ServerTools } from '#lib/ipc/devops-server.js';

	interface Props {
		open: boolean;
		tool: ServerTool;
		projectId: string;
		server: RunServer | null;
		onclose: () => void;
		onsave: (server: RunServer | null) => Promise<void> | void;
	}
	let { open, tool, projectId, server, onclose, onsave }: Props = $props();

	let sessions = $state<SessionConfig[]>([]);
	let sessionId = $state('');
	let folder = $state('');
	let busy = $state(false);
	let error = $state('');
	let checking = $state(false);
	let found = $state<ServerTools | null>(null);
	let checkError = $state('');

	$effect(() => {
		if (!open) return;
		untrack(() => {
			sessionId = server?.sessionId ?? '';
			folder = server?.folder ?? '';
			error = '';
			found = null;
			checkError = '';
			sessionList()
				.then((all) => {
					sessions = all.filter((s) => sessionKind(s) === 'ssh').sort((a, b) => a.name.localeCompare(b.name));
				})
				.catch(() => {
					sessions = [];
				});
		});
	});

	let defaultFolder = $derived(`~/.reachercm/${tool}/${projectId}`);
	let wanted = $derived(tool === 'ansible' ? ['ansible-playbook'] : ['tofu', 'terraform']);

	async function check() {
		if (!sessionId) return;
		checking = true;
		found = null;
		checkError = '';
		try {
			found = await devopsServerCheck(tool, sessionId);
		} catch (e) {
			checkError = String(e);
		} finally {
			checking = false;
		}
	}

	async function save(clear = false) {
		if (!clear && !sessionId) {
			error = t('devops.server_pick');
			return;
		}
		busy = true;
		error = '';
		try {
			await onsave(clear ? null : { sessionId, folder: folder.trim() });
			onclose();
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}
</script>

<Modal {open} {onclose} title={t('devops.server_title')} maxWidth="560px" fullOnPhone>
	<div class="server-form">
		<p class="hint">{t(tool === 'ansible' ? 'devops.server_intro_ansible' : 'devops.server_intro_tofu')}</p>

		<label class="field">
			<span class="label">{t('devops.server_session')}</span>
			<select class="server-session" bind:value={sessionId} onchange={() => (found = null)}>
				<option value="" disabled>{t('devops.server_pick')}</option>
				{#each sessions as s (s.id)}
					<option value={s.id}>{s.name} · {s.username ? `${s.username}@` : ''}{s.host}</option>
				{/each}
			</select>
		</label>
		{#if sessions.length === 0}
			<p class="hint">{t('devops.server_no_sessions')}</p>
		{/if}

		<label class="field">
			<span class="label">{t('devops.server_folder')}</span>
			<input class="server-folder mono" type="text" bind:value={folder} placeholder={defaultFolder} spellcheck="false" autocomplete="off" />
		</label>
		<p class="hint">{t(tool === 'ansible' ? 'devops.server_folder_hint_ansible' : 'devops.server_folder_hint_tofu')}</p>

		<div class="check-row">
			<Button variant="secondary" size="sm" disabled={!sessionId || checking} onclick={check}>
				{checking ? t('devops.server_checking') : t('devops.server_check')}
			</Button>
			{#if found}
				<div class="found">
					{#each wanted as program (program)}
						{@const hit = found.found.find((f) => f.program === program)}
						<span class="chip" class:ok={!!hit} class:bad={!hit}>
							<span class="dot"></span>
							<span class="mono">{program}</span>
							<span class="dim">{hit ? hit.version : t('devops.server_missing')}</span>
						</span>
					{/each}
				</div>
			{/if}
		</div>
		{#if found && !found.found.length}
			<p class="hint warn">{t(tool === 'ansible' ? 'devops.server_install_ansible' : 'devops.server_install_tofu')}</p>
		{/if}
		{#if checkError}
			<p class="error">{checkError}</p>
		{/if}
		{#if error}
			<p class="error">{error}</p>
		{/if}
	</div>

	{#snippet actions()}
		{#if server}
			<Button variant="ghost" size="sm" disabled={busy} onclick={() => save(true)}>{t('devops.server_remove')}</Button>
		{/if}
		<Button variant="secondary" size="sm" disabled={busy} onclick={onclose}>{t('common.cancel')}</Button>
		<Button variant="primary" size="sm" disabled={busy || !sessionId} onclick={() => save()}>{t('common.save')}</Button>
	{/snippet}
</Modal>

<style>
	.server-form {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.label {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-secondary);
	}

	select,
	input {
		padding: 7px 10px;
		font-size: 0.8125rem;
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		font-family: inherit;
		min-width: 0;
	}

	.mono {
		font-family: var(--font-mono);
	}

	.hint {
		margin: 0;
		font-size: 0.75rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.hint.warn {
		color: var(--color-warning, #d29922);
	}

	.error {
		margin: 0;
		font-size: 0.75rem;
		color: var(--color-danger);
		word-break: break-word;
	}

	.check-row {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px;
	}

	.found {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 3px 9px;
		border: 1px solid var(--color-border);
		border-radius: 10px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		min-width: 0;
	}

	.dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--color-text-tertiary);
		flex: none;
	}

	.chip.ok .dot {
		background: var(--color-success);
	}

	.chip.bad .dot {
		background: var(--color-danger);
	}

	.dim {
		color: var(--color-text-tertiary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
