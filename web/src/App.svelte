<script lang="ts">
	import { onMount } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import { AuthError, finishSignIn, isCallback, signIn, signOut, signedIn } from './lib/auth';
	import { ApprovalError, Request, TRANSFER, type Transfer } from './lib/approval';
	import * as store from './lib/store';
	import { load, unlock, type VaultView } from './lib/vault';
	import { readerError, type WebIdentity } from './lib/wasm';
	import icon from '../../static/app-icon.png';
	import SessionView from './SessionView.svelte';
	import type { Found } from './lib/route';
	import type { Session } from './lib/vault';

	type Stage = 'loading' | 'signed-out' | 'approve' | 'locked' | 'open';

	const IDLE_LOCK_MS = 15 * 60 * 1000;

	let stage = $state<Stage>('loading');
	let error = $state('');
	let busy = $state(false);

	let request: Request | null = null;
	let code = $state('');
	let requested = $state(false);
	let poll: ReturnType<typeof setTimeout> | undefined;

	let transfer: Transfer | null = null;
	let password = $state('');
	let identity: WebIdentity | null = null;
	let vaults = $state<VaultView[]>([]);
	let search = $state('');
	interface Tab {
		key: number;
		title: string;
		found: Found;
	}
	let tabs = $state<Tab[]>([]);
	/** The tab showing; null: the session list. */
	let active = $state<number | null>(null);
	let nextKey = 1;
	let idle: ReturnType<typeof setTimeout> | undefined;

	function authMessage(e: unknown): string {
		if (e instanceof ApprovalError) return t(e.key);
		if (e instanceof AuthError) return t(`web.auth_${e.code}`);
		return t('web.error');
	}

	async function route() {
		error = '';
		if (!(await signedIn())) {
			stage = 'signed-out';
			return;
		}
		transfer = (await store.get<Transfer>(TRANSFER)) ?? null;
		stage = transfer ? 'locked' : 'approve';
	}

	onMount(() => {
		(async () => {
			try {
				if (isCallback()) await finishSignIn();
			} catch (e) {
				error = authMessage(e);
			}
			const shown = error;
			await route();
			if (shown) error = shown;
		})();
		// Capture: the terminal stops keydown from bubbling, and typing in a
		// session must keep the page from locking.
		const activity = () => armIdle();
		for (const name of ['pointerdown', 'keydown']) addEventListener(name, activity, true);
		// A file dropped outside the file browser would make the browser
		// open it in place of the page, ending every session.
		const keepPage = (event: DragEvent) => {
			if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
		};
		addEventListener('dragover', keepPage);
		addEventListener('drop', keepPage);
		return () => {
			for (const name of ['pointerdown', 'keydown']) removeEventListener(name, activity, true);
			removeEventListener('dragover', keepPage);
			removeEventListener('drop', keepPage);
			clearTimeout(poll);
			clearTimeout(idle);
		};
	});

	async function onSignIn() {
		busy = true;
		await signIn().catch((e) => {
			error = authMessage(e);
			busy = false;
		});
	}

	async function onSignOut() {
		lock();
		await request?.cancel();
		request = null;
		await signOut();
		stage = 'signed-out';
	}

	async function requestAccess() {
		error = '';
		busy = true;
		try {
			request = await Request.start();
			requested = true;
			code = '';
			step();
		} catch (e) {
			fail(e);
		} finally {
			busy = false;
		}
	}

	function step() {
		poll = setTimeout(async () => {
			const current = request;
			if (!current) return;
			try {
				const state = await current.poll();
				if (current !== request) return;
				code = state.code ?? '';
				if (state.done) {
					request = null;
					requested = false;
					await route();
					return;
				}
				step();
			} catch (e) {
				if (current === request) fail(e);
			}
		}, 2000);
	}

	function fail(e: unknown) {
		error = authMessage(e);
		void request?.cancel();
		request = null;
		requested = false;
		if (e instanceof AuthError && e.code === 'signed_out') stage = 'signed-out';
	}

	async function cancelRequest() {
		clearTimeout(poll);
		await request?.cancel();
		request = null;
		requested = false;
		code = '';
	}

	async function onUnlock(event: SubmitEvent) {
		event.preventDefault();
		if (!transfer || !password) return;
		error = '';
		busy = true;
		// Let the page paint "Unlocking..." before Argon2id holds the thread.
		await new Promise((resolve) => setTimeout(resolve, 30));
		try {
			identity = await unlock(transfer, password);
			password = '';
			vaults = await load(identity, transfer);
			stage = 'open';
			armIdle();
		} catch (e) {
			const code = readerError(e);
			error = code === 'wrong_password' ? t('web.wrong_password') : authMessage(e);
			identity?.free();
			identity = null;
		} finally {
			busy = false;
		}
	}

	async function reload() {
		if (!identity || !transfer) return;
		busy = true;
		error = '';
		try {
			vaults = await load(identity, transfer);
		} catch (e) {
			error = authMessage(e);
		} finally {
			busy = false;
		}
	}

	function lock() {
		clearTimeout(idle);
		tabs = [];
		active = null;
		identity?.free();
		identity = null;
		vaults = [];
		search = '';
		if (stage === 'open') stage = 'locked';
	}

	function armIdle() {
		clearTimeout(idle);
		if (identity) idle = setTimeout(lock, IDLE_LOCK_MS);
	}

	async function forgetVaults() {
		lock();
		await store.remove(TRANSFER);
		transfer = null;
		stage = 'approve';
	}

	/** A saved session by id in any open vault, with its vault's credentials. */
	function lookup(id: string): Found | undefined {
		for (const vault of vaults) {
			const s = vault.sessions.find((x) => x.id === id);
			if (s) return { raw: s.raw, credentials: vault.credentials };
		}
		return undefined;
	}

	function openTab(session: Session, vault: VaultView) {
		const same = tabs.filter((tab) => tab.found.raw === session.raw).length;
		const key = nextKey++;
		tabs.push({ key, title: same ? `${session.name} (${same + 1})` : session.name, found: { raw: session.raw, credentials: vault.credentials } });
		active = key;
	}

	function closeTab(key: number) {
		const at = tabs.findIndex((tab) => tab.key === key);
		if (at < 0) return;
		tabs.splice(at, 1);
		if (active === key) active = tabs[Math.min(at, tabs.length - 1)]?.key ?? null;
	}

	const CONNECTABLE = new Set(['ssh', 'telnet', 'vnc', 'rdp']);

	const query = $derived(search.trim().toLowerCase());
	const shown = $derived(
		vaults.map((vault) => ({
			...vault,
			sessions: query
				? vault.sessions.filter((s) =>
						[s.name, s.host, s.username, s.folder, s.kind, ...s.tags].some((v) => v.toLowerCase().includes(query))
					)
				: vault.sessions
		}))
	);
</script>

<main class:wide={stage === 'open'} class:full={active !== null}>
	<header>
		<img src={icon} alt="" width="28" height="28" />
		<h1>Reacher CM</h1>
		<span class="beta">{t('web.beta')}</span>
		<span class="spacer"></span>
		{#if stage === 'open' && active === null}
			<button onclick={reload} disabled={busy}>{t('web.refresh')}</button>
			<button onclick={lock}>{t('web.lock')}</button>
		{/if}
		{#if stage !== 'signed-out' && stage !== 'loading'}
			<button onclick={onSignOut}>{t('web.sign_out')}</button>
		{/if}
	</header>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if stage === 'signed-out'}
		<section class="card">
			<h2>{t('web.sign_in_title')}</h2>
			<p>{t('web.sign_in_body')}</p>
			<button class="primary" onclick={onSignIn} disabled={busy}>{t('web.sign_in')}</button>
		</section>
	{:else if stage === 'approve'}
		<section class="card">
			<h2>{t('sync_account.link_title')}</h2>
			<p>{t('web.approval_body')}</p>
			{#if !requested}
				<button class="primary" onclick={requestAccess} disabled={busy}>{t('sync_account.link_start')}</button>
			{:else if code}
				<p>{t('sync_account.link_compare')}</p>
				<p class="code" aria-live="polite">{code.slice(0, 3)} {code.slice(3)}</p>
				<p class="muted">{t('web.approval_waiting_approve')}</p>
				<button onclick={cancelRequest}>{t('web.cancel')}</button>
			{:else}
				<p class="muted">{t('sync_account.link_waiting_approver')}</p>
				<button onclick={cancelRequest}>{t('web.cancel')}</button>
			{/if}
		</section>
	{:else if stage === 'locked'}
		<form class="card" onsubmit={onUnlock}>
			<h2>{t('web.unlock_title')}</h2>
			<p>{t('web.unlock_body')}</p>
			<input
				type="password"
				autocomplete="current-password"
				placeholder={t('web.master_password')}
				aria-label={t('web.master_password')}
				bind:value={password}
				disabled={busy}
			/>
			<div class="row">
				<button class="primary" type="submit" disabled={busy || !password}>
					{busy ? t('web.unlocking') : t('web.unlock')}
				</button>
				<button type="button" class="link" onclick={forgetVaults} disabled={busy}>{t('web.forget_vaults')}</button>
			</div>
		</form>
	{/if}

	{#if stage === 'open' && tabs.length > 0}
		<nav class="tabs" aria-label={t('web.tabs')}>
			<button class="tab" class:active={active === null} onclick={() => (active = null)}>{t('web.tab_sessions')}</button>
			{#each tabs as tab (tab.key)}
				<span class="tab" class:active={active === tab.key}>
					<button class="tab-name" onclick={() => (active = tab.key)}>{tab.title}</button>
					<button class="tab-close" onclick={() => closeTab(tab.key)} title={t('web.close_tab')} aria-label={t('web.close_tab')}>×</button>
				</span>
			{/each}
		</nav>
		{#each tabs as tab (tab.key)}
			<div class="pane" hidden={active !== tab.key}>
				<SessionView found={tab.found} {lookup} active={active === tab.key} onclose={() => closeTab(tab.key)} />
			</div>
		{/each}
	{/if}

	{#if stage === 'open' && active === null}
		<input class="search" type="search" placeholder={t('web.search')} aria-label={t('web.search')} bind:value={search} />
		<p class="muted">{t('web.read_only_note')}</p>
		{#if vaults.length === 0}
			<p class="muted">{t('web.no_vaults')}</p>
		{/if}
		{#each shown as vault (vault.id)}
			<section class="vault">
				<h2>
					{vault.name || t('web.vault_unnamed')}
					{#if vault.organization}<span class="org">{vault.organization}</span>{/if}
				</h2>
				{#if vault.error}
					<p class="error">{t(vault.error)}</p>
				{:else if vault.sessions.length === 0}
					<p class="muted">{query ? t('web.no_matches') : t('web.no_sessions')}</p>
				{:else}
					<table>
						<thead>
							<tr>
								<th>{t('web.col_name')}</th>
								<th>{t('web.col_type')}</th>
								<th>{t('web.col_address')}</th>
								<th>{t('web.col_user')}</th>
								<th>{t('web.col_folder')}</th>
								<th></th>
							</tr>
						</thead>
						<tbody>
							{#each vault.sessions as s (s.id)}
								<tr>
									<td>{s.name}</td>
									<td class="kind">{s.kind.toUpperCase()}</td>
									<td class="mono">{s.host}{s.port ? `:${s.port}` : ''}</td>
									<td class="mono">{s.username}</td>
									<td class="muted">{s.folder}</td>
									<td class="actions">
										{#if CONNECTABLE.has(s.kind)}
											<button onclick={() => openTab(s, vaults.find((v) => v.id === vault.id)!)}>{t('web.connect')}</button>
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{/if}
			</section>
		{/each}
	{:else if stage === 'loading'}
		<p class="muted">{t('web.loading')}</p>
	{/if}
</main>

<style>
	main {
		max-width: 520px;
		margin: 0 auto;
		padding: 16px;
	}
	main.wide {
		max-width: 1100px;
	}
	main.full {
		max-width: none;
	}
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		margin-bottom: 20px;
	}
	h1 {
		font-size: 18px;
		margin: 0;
	}
	h2 {
		font-size: 16px;
		margin: 0 0 8px;
	}
	.beta {
		font-size: 11px;
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 1px 8px;
		color: var(--text-2);
	}
	.spacer {
		flex: 1;
	}
	.card {
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 20px;
		display: flex;
		flex-direction: column;
		gap: 12px;
		align-items: flex-start;
	}
	.card p {
		margin: 0;
		line-height: 1.5;
	}
	.row {
		display: flex;
		gap: 10px;
		align-items: center;
	}
	.link {
		background: none;
		border: none;
		color: var(--text-2);
		text-decoration: underline;
	}
	.code {
		font-size: 32px;
		font-family: ui-monospace, monospace;
		letter-spacing: 4px;
	}
	.muted {
		color: var(--text-2);
	}
	.error {
		color: var(--danger);
	}
	.search {
		margin-bottom: 8px;
	}
	.vault {
		margin-top: 20px;
	}
	.org {
		font-size: 12px;
		font-weight: normal;
		color: var(--text-2);
		margin-left: 8px;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		background: var(--bg-2);
		border: 1px solid var(--border);
		border-radius: 8px;
	}
	th,
	td {
		text-align: left;
		padding: 7px 10px;
		border-bottom: 1px solid var(--border);
	}
	th {
		font-weight: 600;
		color: var(--text-2);
		font-size: 12px;
	}
	.mono {
		font-family: ui-monospace, monospace;
		font-size: 13px;
	}
	.actions {
		text-align: right;
		padding: 4px 8px;
	}
	.actions button {
		padding: 3px 12px;
	}
	.kind {
		font-size: 11px;
		color: var(--text-2);
	}
	.tabs {
		display: flex;
		gap: 4px;
		overflow-x: auto;
		border-bottom: 1px solid var(--border);
		margin-bottom: 12px;
	}
	.tab {
		display: inline-flex;
		align-items: center;
		border: 1px solid var(--border);
		border-bottom: none;
		border-radius: 8px 8px 0 0;
		background: var(--bg-2);
		white-space: nowrap;
	}
	button.tab,
	.tab button {
		border: none;
		background: none;
		border-radius: 8px 8px 0 0;
	}
	button.tab {
		border: 1px solid var(--border);
		border-bottom: none;
		background: var(--bg-2);
	}
	.tab.active {
		background: var(--bg-3);
		border-color: var(--accent);
	}
	.tab-name {
		max-width: 220px;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.tab-close {
		padding: 6px 10px 6px 2px;
		color: var(--text-2);
	}
	.pane[hidden] {
		display: none;
	}
	@media (max-width: 640px) {
		th:nth-child(4),
		td:nth-child(4),
		th:nth-child(5),
		td:nth-child(5) {
			display: none;
		}
	}
</style>
