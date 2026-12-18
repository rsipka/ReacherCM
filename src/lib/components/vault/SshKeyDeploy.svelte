<!--
	Put a vault key on many servers, take a key off them, or rotate one for
	another: pick saved SSH sessions (and the jump servers on their way),
	where on each server the key lives, then watch each one log in, make the
	change, and prove a login still works. The work itself is in
	#lib/sessions/key-deploy and src-tauri/src/ssh/key_deploy.rs.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { sessionList, sessionListFolders, sessionKind, sessionUpdate, type SessionConfig, type Folder, type AuthMethod } from '#lib/ipc/sessions.js';
	import { savedCredentialList, savedCredentialUpdate, type SavedCredential } from '#lib/ipc/savedCredentials.js';
	import { sshKeyList, type DeployTarget, type StoredKeyInfo } from '#lib/ipc/sshkeys.js';
	import { sessionHost, jumpHosts, deployAll, type DeployHost, type HostResult, type Operation } from '#lib/sessions/key-deploy.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';

	interface Props {
		mode: 'deploy' | 'remove' | 'rotate';
		/** The vault key to deploy, remove, or rotate away from. */
		key?: StoredKeyInfo;
		immurok?: { publicKey: string; fingerprint: string };
		/** Remove only: a key seen on a server but not in the vault. */
		foreign?: { line: string; label: string };
		/** Sessions to start with instead of the usual ones, e.g. the servers
		 *  a key was seen on. Jump servers then start unticked. */
		preselect?: string[];
		/** Start with another user's file (through sudo) as the target. */
		presetUser?: string;
		onclose: () => void;
	}
	let { mode, key, immurok, foreign, preselect, presetUser, onclose }: Props = $props();

	let sessions = $state<SessionConfig[]>([]);
	let folders = $state<Folder[]>([]);
	let keys = $state<StoredKeyInfo[]>([]);
	let creds = $state<SavedCredential[]>([]);
	let loading = $state(true);
	let query = $state('');
	let chosen = $state<string[]>([]);
	/** Jump servers left out; every one listed is in unless unticked. */
	let jumpsOff = $state<string[]>([]);
	let hardwareJumps = $state<string[]>([]);
	let targetKind = $state<DeployTarget['kind']>('login');
	let userName = $state('');
	let filePath = $state('~/.ssh/authorized_keys');
	let passphrase = $state('');
	let commentOut = $state(false);
	let dropBackups = $state(false);
	let newKeyId = $state('');
	let phase = $state<'pick' | 'running' | 'done'>('pick');
	let results = $state<Record<string, HostResult>>({});
	let ran = $state<DeployHost[]>([]);
	let switching = $state(false);
	let switched = $state(false);

	/** The key a login is tested with: the deployed one, or the new one. */
	let loginKey = $derived(mode === 'rotate' ? keys.find((k) => k.id === newKeyId) : mode === 'deploy' ? key : undefined);
	let addOnly = $derived(mode === 'rotate' && targetKind === 'path');
	let needsPassphrase = $derived(!addOnly && !!loginKey && loginKey.encrypted && !loginKey.hasPassphrase);
	let newKeys = $derived(keys.filter((k) => k.id !== key?.id && k.available && !!k.publicKey));
	let keyName = $derived((immurok ? 'Immurok' : key?.name) ?? foreign?.label ?? '');

	onMount(async () => {
		try {
			const [s, f, k, c] = await Promise.all([
				sessionList(),
				sessionListFolders().catch(() => []),
				mode === 'rotate' ? sshKeyList().catch(() => []) : Promise.resolve([]),
				mode === 'rotate' ? savedCredentialList().catch(() => []) : Promise.resolve([])
			]);
			sessions = s.filter((x) => sessionKind(x) === 'ssh');
			folders = f;
			keys = k;
			creds = c;
			// The newest other key is the likeliest replacement.
			const newest = [...k].filter((x) => x.id !== key?.id && x.available && !!x.publicKey).sort((a, b) => b.createdAt - a.createdAt)[0];
			if (newest) newKeyId = newest.id;
			// Removing or rotating a vault key: start with the sessions that log in with it.
			if (presetUser) {
				targetKind = 'user';
				userName = presetUser;
			}
						if (preselect?.length) {
				chosen = sessions.filter((x) => preselect.includes(x.id)).map((x) => x.id);
				jumpsOff = jumpHosts(sessions.filter((x) => chosen.includes(x.id)), sessions).map((j) => j.id);
			} else if (key && mode !== 'deploy') chosen = sessions.filter((x) => usesKey(x, key.id)).map((x) => x.id);
		} finally {
			loading = false;
		}
	});

	function usesKey(s: SessionConfig, id: string): boolean {
		return (s.auth_method.type === 'Key' && s.auth_method.key_id === id) || (s.jump_chain ?? []).some((j) => j.auth_method.type === 'Key' && j.auth_method.key_id === id);
	}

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
	// Still connect through the selected routes, without editing the jump servers.
	let jumps = $derived(addOnly ? [] : jumpHosts(picked, sessions));
	let targets = $derived([...picked.map(sessionHost), ...jumps.filter((j) => immurok ? hardwareJumps.includes(j.id) : !jumpsOff.includes(j.id))]);

	let targetReady = $derived(
		targetKind === 'user' ? /^[A-Za-z0-9._@-]+$/.test(userName.trim()) && !userName.trim().startsWith('-') : targetKind === 'path' ? filePath.trim().length > 0 : true
	);
	let ready = $derived(
		phase === 'pick' &&
			targets.length > 0 &&
			targetReady &&
			(!needsPassphrase || passphrase.length > 0) &&
			(mode !== 'rotate' || !!newKeyId)
	);

	function toggle(ids: string[], on: boolean): void {
		chosen = on ? [...new Set([...chosen, ...ids])] : chosen.filter((x) => !ids.includes(x));
	}

	function target(): DeployTarget {
		if (targetKind === 'user') return { kind: 'user', name: userName.trim() };
		if (targetKind === 'path') return { kind: 'path', path: filePath.trim() };
		if (targetKind === 'windowsAdmin') return { kind: 'windowsAdmin' };
		return { kind: 'login' };
	}

	function operation(): Operation {
		const pass = needsPassphrase ? passphrase : undefined;
		if (mode === 'rotate') return { kind: 'rotate', oldKeyId: key!.id, newKeyId, passphrase: pass };
		if (mode === 'remove') return key ? { kind: 'remove', keyId: key.id, comment: commentOut } : { kind: 'remove', publicKey: foreign?.line, comment: commentOut };
		if (immurok) return { kind: 'immurok', publicKey: immurok.publicKey };
		return { kind: 'deploy', keyId: key!.id, passphrase: pass };
	}

	async function start(): Promise<void> {
		if (!ready) return;
		ran = targets;
		results = Object.fromEntries(ran.map((h) => [h.id, { state: 'waiting' } as HostResult]));
		phase = 'running';
		const jumpIds = new Set(jumps.map((j) => j.id));
		await deployAll(ran, {
			op: operation(),
			target: target(),
			dropBackups,
			isJump: (h) => jumpIds.has(h.id),
			onstep: (h, r) => {
				results[h.id] = r;
			}
		}, immurok ? 1 : 4);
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

	// After a rotation: what still logs in with the old key, and can move.
	let rotatedIds = $derived(new Set(Object.entries(results).filter(([, r]) => r.result === 'rotated').map(([id]) => id)));
	/** Sessions with their own login (not a saved credential's) on the old key, on a rotated server. */
	let sessionsToSwitch = $derived(
		mode === 'rotate' && key
			? sessions.filter((s) => rotatedIds.has(s.id) && (!s.credential || s.credential.missing) && !s.credential?.personal_target && s.auth_method.type === 'Key' && s.auth_method.key_id === key.id)
			: []
	);
	/** Saved credentials on the old key, and the sessions using them that were not rotated. */
	let credsOnOldKey = $derived(
		mode === 'rotate' && key
			? creds
					.filter((c) => c.auth_method.type === 'Key' && c.auth_method.key_id === key.id)
					.map((c) => ({ cred: c, notRotated: sessions.filter((s) => s.credential?.id === c.id && !s.credential.missing && !rotatedIds.has(s.id)).map((s) => s.name) }))
			: []
	);
	let credsToSwitch = $derived(credsOnOldKey.filter((x) => x.notRotated.length === 0).map((x) => x.cred));

	function onNewKey(a: AuthMethod): AuthMethod {
		return { ...a, key_id: newKeyId, path: undefined, passphrase: undefined, passphrase_ref: null };
	}

	async function switchToNew(): Promise<void> {
		switching = true;
		try {
			for (const s of sessionsToSwitch) await sessionUpdate({ ...s, auth_method: onNewKey(s.auth_method) });
			for (const c of credsToSwitch) await savedCredentialUpdate({ ...c, auth_method: onNewKey(c.auth_method) });
			switched = true;
			addToast(t('sshkeys.rotate_switched'), 'success');
		} catch (e) {
			addToast(String(e), 'error');
		} finally {
			switching = false;
		}
	}
</script>

<Modal open={true} onclose={() => phase !== 'running' && onclose()} title={t(`sshkeys.${mode}_title`, { name: keyName })} maxWidth="620px">
	{#if phase === 'pick'}
		<div class="body">
			{#if immurok}
				<p class="mono sub">{immurok.fingerprint}</p>
				<p class="note">{t('sshkeys.immurok_touch')}</p>
			{/if}
			{#if mode === 'rotate'}
				<section>
					<span class="field-label">{t('sshkeys.rotate_new_key')}</span>
					{#if newKeys.length === 0 && !loading}
						<p class="note">{t('sshkeys.rotate_no_new_key')}</p>
					{:else}
						<select class="select" bind:value={newKeyId}>
							{#each newKeys as k (k.id)}
								<option value={k.id}>{k.name}{k.algo ? ` · ${k.algo}` : ''}</option>
							{/each}
						</select>
					{/if}
				</section>
			{/if}
			{#if mode === 'remove' && foreign}
				<p class="mono sub">{foreign.line}</p>
			{/if}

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
									{#if key && mode !== 'deploy' && usesKey(s, key.id)}<span class="tag">{t('sshkeys.deploy_uses_key')}</span>{/if}
									{#if immurok && h.platform === 'mikrotik'}<span class="warn" title={t('sshkeys.deploy_blocked_immurok_routeros')}>!</span>
									{:else if h.blocked}<span class="warn" title={t(`sshkeys.deploy_blocked_${h.blocked}`)}>!</span>{/if}
								</label>
							{/each}
						{/each}
					{/if}
				</div>
			</section>

			{#if jumps.length > 0}
				<section>
					<span class="field-label">{t('sshkeys.deploy_jumps')}</span>
					{#if !immurok}<p class="note">{t('sshkeys.deploy_jumps_hint')}</p>{/if}
					{#each jumps as j (j.id)}
						<label class="check" class:blocked={!!j.blocked}>
							<input
								type="checkbox"
								checked={immurok ? hardwareJumps.includes(j.id) : !jumpsOff.includes(j.id)}
								onchange={(e) => {
									const on = e.currentTarget.checked;
									if (immurok) hardwareJumps = on ? [...hardwareJumps, j.id] : hardwareJumps.filter((x) => x !== j.id);
									else jumpsOff = on ? jumpsOff.filter((x) => x !== j.id) : [...jumpsOff, j.id];
								}}
							/>
							<span class="name">{j.name}</span>
							{#if immurok && j.platform === 'mikrotik'}<span class="warn" title={t('sshkeys.deploy_blocked_immurok_routeros')}>!</span>{/if}
							<span class="host">{t('sshkeys.deploy_jump_for', { names: (j.jumpFor ?? []).join(', ') })}</span>
						</label>
					{/each}
				</section>
			{/if}

			<section>
				<span class="field-label">{t(mode === 'deploy' ? 'sshkeys.deploy_target' : 'sshkeys.remove_target')}</span>
				<label class="radio"><input type="radio" bind:group={targetKind} value="login" /> <span>{t('sshkeys.deploy_target_login')}</span></label>
				<label class="radio"><input type="radio" bind:group={targetKind} value="user" /> <span>{t('sshkeys.deploy_target_user')}</span></label>
				{#if targetKind === 'user'}
					<div class="indent"><Input bind:value={userName} placeholder={t('sshkeys.deploy_target_user_placeholder')} /></div>
				{/if}
				{#if !immurok}
					<label class="radio"><input type="radio" bind:group={targetKind} value="path" /> <span>{t('sshkeys.deploy_target_path')}</span></label>
					{#if targetKind === 'path'}
						<div class="indent"><Input bind:value={filePath} /></div>
					{/if}
				{/if}
				<label class="radio"><input type="radio" bind:group={targetKind} value="windowsAdmin" /> <span>{t('sshkeys.deploy_target_windows_admin')}</span></label>
				<p class="note">{t('sshkeys.deploy_target_hint')}</p>
			</section>

			<section>
				{#if mode === 'remove'}
					<label class="check"><input type="checkbox" bind:checked={commentOut} /> <span>{t('sshkeys.remove_comment_out')}</span></label>
				{/if}
				{#if !addOnly}
					<label class="check"><input type="checkbox" bind:checked={dropBackups} /> <span>{t('sshkeys.deploy_drop_backups')}</span></label>
				{/if}
			</section>

			{#if needsPassphrase}
				<section>
					<Input type="password" bind:value={passphrase} label={t('sshkeys.deploy_passphrase')} />
				</section>
			{/if}

			{#if addOnly}
				<p class="note warn-text">{t('sshkeys.rotate_add_only')}</p>
			{:else if !targets.length || targets.some((h) => h.platform === 'posix')}
				<p class="note warn-text">{t('sshkeys.posix_verification')}</p>
			{:else}
				<p class="note">{t(`sshkeys.${mode}_how`)}</p>
			{/if}
		</div>
	{:else}
		<div class="body">
			{#if phase === 'done'}
				<p class="summary">
					{#if mode === 'deploy' || addOnly}
						{t('sshkeys.deploy_summary', { added: count('added') + count('unverified'), present: count('present'), failed: count('failed'), skipped: count('skipped') })}
					{:else if mode === 'remove'}
						{t('sshkeys.remove_summary', { removed: count('removed'), absent: count('absent'), failed: count('failed'), skipped: count('skipped') })}
					{:else}
						{t('sshkeys.rotate_summary', { rotated: count('rotated'), failed: count('failed'), skipped: count('skipped') })}
					{/if}
				</p>
				{#if addOnly && count('unverified') + count('present') > 0}
					<p class="note warn-text">{t('sshkeys.rotate_add_only')}</p>
					<div class="sub mono">{loginKey?.fingerprint || loginKey?.publicKey}</div>
				{/if}
			{/if}
			<ul class="results">
				{#each ran as h (h.id)}
					{@const r = results[h.id]}
					<li class="result" data-result={r?.result ?? r?.state}>
						<div class="row">
							<span class="name">{h.name}</span>
							<span class="status">{line(r)}</span>
						</div>
						{#if r?.reason === 'sshkeys.manual_cleanup' || r?.reason === 'sshkeys.manual_restore'}
							{@const affected = r.reason === 'sshkeys.manual_cleanup' ? (immurok ?? loginKey) : key}
							<div class="sub mono">{affected?.fingerprint || affected?.publicKey || foreign?.line}</div>
						{/if}
						{#if r?.file}<div class="sub mono">{r.file}</div>{/if}
						{#if r?.detail}<div class="sub mono detail">{r.detail}</div>{/if}
					</li>
				{/each}
			</ul>
			{#if phase === 'done' && mode === 'rotate' && rotatedIds.size > 0 && (sessionsToSwitch.length > 0 || credsOnOldKey.length > 0)}
				<section class="switch">
					<span class="field-label">{t('sshkeys.rotate_switch_title')}</span>
					<p class="note">{t('sshkeys.rotate_switch_hint', { sessions: sessionsToSwitch.length, credentials: credsToSwitch.length })}</p>
					{#each credsOnOldKey.filter((x) => x.notRotated.length > 0) as x (x.cred.id)}
						<p class="note warn-text">{t('sshkeys.rotate_cred_kept', { name: x.cred.name, sessions: x.notRotated.join(', ') })}</p>
					{/each}
					{#if sessionsToSwitch.length + credsToSwitch.length > 0}
						<div>
							<Button variant="primary" size="sm" disabled={switching || switched} onclick={() => void switchToNew()}>
								{switched ? t('sshkeys.rotate_switched') : t('sshkeys.rotate_switch')}
							</Button>
						</div>
					{/if}
				</section>
			{/if}
		</div>
	{/if}
	{#snippet actions()}
		{#if phase === 'pick'}
			<Button variant="ghost" onclick={onclose}>{t('common.cancel')}</Button>
			<Button variant={mode === 'remove' ? 'danger' : 'primary'} disabled={!ready} onclick={() => void start()}>{t(addOnly ? 'sshkeys.deploy_start' : `sshkeys.${mode}_start`, { count: targets.length })}</Button>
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
	.tag {
		flex-shrink: 0;
		padding: 0 6px;
		border-radius: 8px;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		background-color: var(--color-surface-hover);
	}

	.select {
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		background-color: var(--color-bg-elevated);
		color: var(--color-text-primary);
		font-size: 0.8125rem;
	}

	.switch {
		padding-top: 12px;
		border-top: 1px solid var(--color-border);
	}

	.warn-text {
		color: var(--color-warning, #d97706);
	}

	.result[data-result='removed'] .status,
	.result[data-result='rotated'] .status,
	.result[data-result='absent'] .status {
		color: var(--color-success, #16a34a);
	}
</style>
