<!--
	Put a vault key on many servers: pick saved SSH sessions (and the jump
	servers on their way), where on each server the key goes, then watch each
	one log in, add the key, and test a login with it. The work itself is in
	#lib/sessions/key-deploy and src-tauri/src/ssh/key_deploy.rs.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { sessionList, sessionListFolders, sessionKind, type SessionConfig, type Folder } from '#lib/ipc/sessions.js';
	import type { DeployTarget, StoredKeyInfo } from '#lib/ipc/sshkeys.js';
	import { sessionHost, jumpHosts, deployAll, type DeployHost, type HostResult } from '#lib/sessions/key-deploy.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		key: StoredKeyInfo;
		onclose: () => void;
	}
	let { key, onclose }: Props = $props();

	let sessions = $state<SessionConfig[]>([]);
	let folders = $state<Folder[]>([]);
	let loading = $state(true);
	let query = $state('');
	let chosen = $state<string[]>([]);
	/** Jump servers left out; every one listed is in unless unticked. */
	let jumpsOff = $state<string[]>([]);
	let targetKind = $state<DeployTarget['kind']>('login');
	let userName = $state('');
	let filePath = $state('~/.ssh/authorized_keys');
	let passphrase = $state('');
	let phase = $state<'pick' | 'running' | 'done'>('pick');
	let results = $state<Record<string, HostResult>>({});
	let ran = $state<DeployHost[]>([]);

	let needsPassphrase = $derived(key.encrypted && !key.hasPassphrase);

	onMount(async () => {
		try {
			const [s, f] = await Promise.all([sessionList(), sessionListFolders().catch(() => [])]);
			sessions = s.filter((x) => sessionKind(x) === 'ssh');
			folders = f;
		} finally {
			loading = false;
		}
	});

	function folderPath(id: string | null): string {
		const names: string[] = [];
		let at = id ? folders.find((f) => f.id === id) : undefined;
		for (let i = 0; at && i < 20; i++) {
			names.unshift(at.name);
			at = at.parent_id ? folders.find((f) => f.id === at?.parent_id) : undefined;
		}
		return names.join(' / ');
	}

	let groups = $derived.by(() => {
		const q = query.trim().toLowerCase();
		const shown = sessions.filter(
			(s) => !q || s.name.toLowerCase().includes(q) || s.host.toLowerCase().includes(q) || folderPath(s.folder_id).toLowerCase().includes(q)
		);
		const by = new Map<string, SessionConfig[]>();
		for (const s of shown) {
			const name = folderPath(s.folder_id);
			by.set(name, [...(by.get(name) ?? []), s]);
		}
		return [...by.entries()]
			.sort(([a], [b]) => (a === '' ? 1 : b === '' ? -1 : a.localeCompare(b)))
			.map(([name, list]) => ({ name, list: list.sort((a, b) => a.name.localeCompare(b.name)) }));
	});

	let picked = $derived(sessions.filter((s) => chosen.includes(s.id)));
	let jumps = $derived(jumpHosts(picked, sessions));
	let targets = $derived([...picked.map(sessionHost), ...jumps.filter((j) => !jumpsOff.includes(j.id))]);

	let targetReady = $derived(
		targetKind === 'user' ? /^[A-Za-z0-9._@-]+$/.test(userName.trim()) && !userName.trim().startsWith('-') : targetKind === 'path' ? filePath.trim().length > 0 : true
	);
	let ready = $derived(phase === 'pick' && targets.length > 0 && targetReady && (!needsPassphrase || passphrase.length > 0));

	function toggle(ids: string[], on: boolean): void {
		chosen = on ? [...new Set([...chosen, ...ids])] : chosen.filter((x) => !ids.includes(x));
	}

	function target(): DeployTarget {
		if (targetKind === 'user') return { kind: 'user', name: userName.trim() };
		if (targetKind === 'path') return { kind: 'path', path: filePath.trim() };
		if (targetKind === 'windowsAdmin') return { kind: 'windowsAdmin' };
		return { kind: 'login' };
	}

	async function start(): Promise<void> {
		if (!ready) return;
		ran = targets;
		results = Object.fromEntries(ran.map((h) => [h.id, { state: 'waiting' } as HostResult]));
		phase = 'running';
		const jumpIds = new Set(jumps.map((j) => j.id));
		await deployAll(ran, {
			keyId: key.id,
			target: target(),
			passphrase: needsPassphrase ? passphrase : undefined,
			isJump: (h) => jumpIds.has(h.id),
			onstep: (h, r) => {
				results[h.id] = r;
			}
		});
		phase = 'done';
	}

	function count(kind: NonNullable<HostResult['result']>): number {
		return Object.values(results).filter((r) => r.result === kind).length;
	}

	function line(r: HostResult | undefined): string {
		if (!r) return '';
		if (r.state !== 'done') return t(`sshkeys.deploy_state_${r.state}`);
		const head = t(`sshkeys.deploy_result_${r.result}`);
		return r.reason ? `${head}: ${t(r.reason)}` : head;
	}
</script>

<Modal open={true} onclose={() => phase !== 'running' && onclose()} title={t('sshkeys.deploy_title', { name: key.name })} maxWidth="620px">
	{#if phase === 'pick'}
		<div class="body">
			<section>
				<div class="head">
					<span class="field-label">{t('sshkeys.deploy_servers')}</span>
					<span class="note">{t('sshkeys.deploy_selected', { count: chosen.length })}</span>
				</div>
				<Input bind:value={query} placeholder={t('sshkeys.deploy_search')} />
				<div class="list">
					{#if loading}
						<span class="note">…</span>
					{:else if sessions.length === 0}
						<span class="note">{t('sshkeys.deploy_none')}</span>
					{:else}
						{#each groups as g (g.name)}
							{@const ids = g.list.map((s) => s.id)}
							<label class="check folder">
								<input type="checkbox" checked={ids.every((id) => chosen.includes(id))} onchange={(e) => toggle(ids, e.currentTarget.checked)} />
								<span>{g.name || t('sshkeys.deploy_no_folder')}</span>
							</label>
							{#each g.list as s (s.id)}
								{@const h = sessionHost(s)}
								<label class="check session" class:blocked={!!h.blocked}>
									<input type="checkbox" checked={chosen.includes(s.id)} onchange={(e) => toggle([s.id], e.currentTarget.checked)} />
									<span class="name">{s.name}</span>
									<span class="host">{s.username ? `${s.username}@` : ''}{s.host}</span>
									{#if h.blocked}<span class="warn" title={t(`sshkeys.deploy_blocked_${h.blocked}`)}>!</span>{/if}
								</label>
							{/each}
						{/each}
					{/if}
				</div>
			</section>

			{#if jumps.length > 0}
				<section>
					<span class="field-label">{t('sshkeys.deploy_jumps')}</span>
					<p class="note">{t('sshkeys.deploy_jumps_hint')}</p>
					{#each jumps as j (j.id)}
						<label class="check" class:blocked={!!j.blocked}>
							<input
								type="checkbox"
								checked={!jumpsOff.includes(j.id)}
								onchange={(e) => (jumpsOff = e.currentTarget.checked ? jumpsOff.filter((x) => x !== j.id) : [...jumpsOff, j.id])}
							/>
							<span class="name">{j.name}</span>
							<span class="host">{t('sshkeys.deploy_jump_for', { names: (j.jumpFor ?? []).join(', ') })}</span>
						</label>
					{/each}
				</section>
			{/if}

			<section>
				<span class="field-label">{t('sshkeys.deploy_target')}</span>
				<label class="radio"><input type="radio" bind:group={targetKind} value="login" /> <span>{t('sshkeys.deploy_target_login')}</span></label>
				<label class="radio"><input type="radio" bind:group={targetKind} value="user" /> <span>{t('sshkeys.deploy_target_user')}</span></label>
				{#if targetKind === 'user'}
					<div class="indent"><Input bind:value={userName} placeholder={t('sshkeys.deploy_target_user_placeholder')} /></div>
				{/if}
				<label class="radio"><input type="radio" bind:group={targetKind} value="path" /> <span>{t('sshkeys.deploy_target_path')}</span></label>
				{#if targetKind === 'path'}
					<div class="indent"><Input bind:value={filePath} /></div>
				{/if}
				<label class="radio"><input type="radio" bind:group={targetKind} value="windowsAdmin" /> <span>{t('sshkeys.deploy_target_windows_admin')}</span></label>
				<p class="note">{t('sshkeys.deploy_target_hint')}</p>
			</section>

			{#if needsPassphrase}
				<section>
					<Input type="password" bind:value={passphrase} label={t('sshkeys.deploy_passphrase')} />
				</section>
			{/if}

			<p class="note">{t('sshkeys.deploy_how')}</p>
		</div>
	{:else}
		<div class="body">
			{#if phase === 'done'}
				<p class="summary">
					{t('sshkeys.deploy_summary', { added: count('added') + count('unverified'), present: count('present'), failed: count('failed'), skipped: count('skipped') })}
				</p>
			{/if}
			<ul class="results">
				{#each ran as h (h.id)}
					{@const r = results[h.id]}
					<li class="result" data-result={r?.result ?? r?.state}>
						<div class="row">
							<span class="name">{h.name}</span>
							<span class="status">{line(r)}</span>
						</div>
						{#if r?.file}<div class="sub mono">{r.file}</div>{/if}
						{#if r?.detail}<div class="sub mono detail">{r.detail}</div>{/if}
					</li>
				{/each}
			</ul>
		</div>
	{/if}
	{#snippet actions()}
		{#if phase === 'pick'}
			<Button variant="ghost" onclick={onclose}>{t('common.cancel')}</Button>
			<Button variant="primary" disabled={!ready} onclick={() => void start()}>{t('sshkeys.deploy_start', { count: targets.length })}</Button>
		{:else}
			<Button variant="primary" disabled={phase === 'running'} onclick={onclose}>{t('common.close')}</Button>
		{/if}
	{/snippet}
</Modal>

<style>
	.body {
		display: flex;
		flex-direction: column;
		gap: 16px;
	}

	section {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.head {
		display: flex;
		justify-content: space-between;
		align-items: baseline;
	}

	.field-label {
		font-size: 0.75rem;
		font-weight: 500;
		color: var(--color-text-secondary);
	}

	.list {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 260px;
		overflow-y: auto;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 8px;
	}

	.check,
	.radio {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
	}

	.check.folder {
		margin-top: 6px;
		font-weight: 600;
	}

	.check.folder:first-child {
		margin-top: 0;
	}

	.check.session {
		padding-left: 20px;
	}

	.check.blocked .name {
		color: var(--color-text-secondary);
	}

	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.host {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.warn {
		flex-shrink: 0;
		width: 16px;
		height: 16px;
		border-radius: 50%;
		font-size: 0.6875rem;
		font-weight: 700;
		line-height: 16px;
		text-align: center;
		color: var(--color-bg-primary, #fff);
		background-color: var(--color-warning, #d97706);
	}

	.indent {
		padding-left: 24px;
	}

	.note {
		margin: 0;
		font-size: 0.75rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.summary {
		margin: 0;
		font-size: 0.8125rem;
		font-weight: 600;
	}

	.results {
		display: flex;
		flex-direction: column;
		gap: 8px;
		margin: 0;
		padding: 0;
		list-style: none;
	}

	.result .row {
		display: flex;
		justify-content: space-between;
		gap: 12px;
		font-size: 0.8125rem;
	}

	.status {
		text-align: right;
		color: var(--color-text-secondary);
	}

	.result[data-result='added'] .status,
	.result[data-result='present'] .status {
		color: var(--color-success, #16a34a);
	}

	.result[data-result='failed'] .status {
		color: var(--color-danger, #ef4444);
	}

	.result[data-result='skipped'] .status,
	.result[data-result='unverified'] .status {
		color: var(--color-warning, #d97706);
	}

	.sub {
		margin-top: 2px;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		overflow-wrap: anywhere;
	}

	.detail {
		white-space: pre-wrap;
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}
</style>
