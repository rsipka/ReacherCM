<script lang="ts" module>
	import type { AuthMethod, RouteStep } from '#lib/ipc/sessions.js';
	import type { SecretRef } from '#lib/ipc/pwmanager.js';

	/** One step of the route as the editor holds it: ports as typed. */
	export interface RouteRow {
		type: 'wireguard' | 'proxy' | 'ssh' | 'jump' | 'link';
		/** WireGuard: the profile. */
		wireguard: string;
		/** Reacher Link: the Sync server, the agent and its name when chosen. */
		linkServer: string;
		linkAgent: string;
		linkName: string;
		/** SSH: the saved session. */
		sessionId: string;
		proxyType: 'socks5' | 'socks4' | 'http';
		host: string;
		port: string;
		username: string;
		password: string;
		passwordRef: SecretRef | null;
		/** A typed-in SSH server: how it logs in (host, port, user above). */
		authType: 'Password' | 'Key' | 'Agent';
		keyPath: string;
		/** A key imported into the vault, kept as it was read. */
		keyId: string;
		passphrase: string;
		passphraseRef: SecretRef | null;
	}

	function blank(type: RouteRow['type']): RouteRow {
		return {
			type,
			wireguard: '',
			linkServer: '',
			linkAgent: '',
			linkName: '',
			sessionId: '',
			proxyType: 'socks5',
			host: '',
			port: '',
			username: '',
			password: '',
			passwordRef: null,
			authType: 'Password',
			keyPath: '',
			keyId: '',
			passphrase: '',
			passphraseRef: null
		};
	}

	/** The editor's rows for a stored route. */
	export function routeRows(steps: RouteStep[]): RouteRow[] {
		return steps.map((s) => {
			if (s.type === 'wireguard') return { ...blank('wireguard'), wireguard: s.id };
			if (s.type === 'link') return { ...blank('link'), linkServer: s.server, linkAgent: s.agent, linkName: s.name ?? '' };
			if (s.type === 'ssh') return { ...blank('ssh'), sessionId: s.session_id };
			if (s.type === 'jump') {
				const a = s.auth_method;
				return {
					...blank('jump'),
					host: s.host,
					port: String(s.port),
					username: s.username,
					authType: a.type,
					password: a.type === 'Password' ? (a.password ?? '') : '',
					passwordRef: a.type === 'Password' ? (a.password_ref ?? null) : null,
					keyPath: a.path ?? '',
					keyId: a.key_id ?? '',
					passphrase: a.type === 'Key' ? (a.passphrase ?? '') : '',
					passphraseRef: a.type === 'Key' ? (a.passphrase_ref ?? null) : null
				};
			}
			const kind = (['socks5', 'socks4', 'http'] as const).find((k) => k === s.proxy_type.toLowerCase()) ?? 'socks5';
			return {
				...blank('proxy'),
				proxyType: kind,
				host: s.host,
				port: String(s.port),
				username: s.username ?? '',
				password: s.password ?? '',
				passwordRef: s.password_ref ?? null
			};
		});
	}

	/** The route the rows make, as stored. */
	export function rowsToRoute(rows: RouteRow[]): RouteStep[] {
		return rows.map((r): RouteStep => {
			if (r.type === 'wireguard') return { type: 'wireguard', id: r.wireguard };
			if (r.type === 'link') return { type: 'link', server: r.linkServer, agent: r.linkAgent, name: r.linkName };
			if (r.type === 'ssh') return { type: 'ssh', session_id: r.sessionId };
			if (r.type === 'jump') {
				let auth: AuthMethod;
				if (r.authType === 'Password') auth = { type: 'Password', password: r.passwordRef ? undefined : r.password || undefined, password_ref: r.passwordRef ?? undefined };
				else if (r.authType === 'Key')
					auth = {
						type: 'Key',
						path: r.keyPath.trim() || undefined,
						key_id: r.keyPath.trim() ? undefined : r.keyId || undefined,
						passphrase: r.passphraseRef ? undefined : r.passphrase || undefined,
						passphrase_ref: r.passphraseRef ?? undefined
					};
				else auth = { type: 'Agent' };
				return { type: 'jump', host: r.host.trim(), port: parseInt(r.port, 10) || 22, username: r.username.trim(), auth_method: auth };
			}
			return {
				type: 'proxy',
				proxy_type: r.proxyType,
				host: r.host.trim(),
				port: parseInt(r.port, 10) || (r.proxyType === 'http' ? 8080 : 1080),
				username: r.username.trim() || null,
				password: r.passwordRef ? null : r.password || null,
				password_ref: r.passwordRef ?? undefined
			};
		});
	}
</script>

<script lang="ts">
	/**
	 * The session editor's Connect through: the steps to the server in order,
	 * a WireGuard tunnel (first only), SOCKS or HTTP proxies and saved SSH
	 * sessions as jump hosts, each reached through the ones before it (see
	 * `crate::route` in the backend).
	 */
	import SessionOptions from './SessionOptions.svelte';
	import Disclosure from '#lib/components/shared/Disclosure.svelte';
	import SecretRefField from '#lib/components/pwmanager/SecretRefField.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import type { SessionConfig } from '#lib/ipc/sessions.js';
	import { linkAgents, type LinkAgents } from '#lib/ipc/link.js';

	interface Props {
		rows: RouteRow[];
		/** WireGuard profiles a route can start with. */
		wireguardProfiles: { id: string; name: string }[];
		/** Saved SSH sessions a route can go through (not this one). */
		sshSessions: SessionConfig[];
		/** An SSH session: its own jump hosts come after the route. */
		withJumps?: boolean;
		disabled?: boolean;
	}

	let { rows = $bindable(), wireguardProfiles, sshSessions, withJumps = false, disabled = false }: Props = $props();

	// Folded until there is something in it; open once a route is read in.
	let open = $state(false);
	let unfolded = false;
	$effect(() => {
		if (!unfolded && rows.length > 0) {
			unfolded = true;
			open = true;
		}
	});

	/** WireGuard and a Reacher Link agent can only be the first step. */
	const firstOnly = (type: RouteRow['type']) => type === 'wireguard' || type === 'link';
	const startsFixed = $derived(rows.length > 0 && firstOnly(rows[0].type));

	// The Sync account's Reacher Link agents, read once a route needs them.
	let agents = $state<LinkAgents | null>(null);
	let agentsError = $state('');
	let agentsLoading = $state(false);
	let agentsAsked = false;
	async function loadAgents(): Promise<void> {
		agentsAsked = true;
		agentsLoading = true;
		agentsError = '';
		try {
			agents = await linkAgents();
			if (!agents) agentsError = t('route.link_signed_out');
		} catch (e) {
			const key = String(e);
			agentsError = key.includes('.') ? t(key) : key;
		} finally {
			agentsLoading = false;
		}
	}
	$effect(() => {
		if (!agentsAsked && rows.some((r) => r.type === 'link')) void loadAgents();
	});

	function pickAgent(row: RouteRow, id: string): void {
		const agent = agents?.agents.find((a) => a.id === id);
		row.linkAgent = id;
		if (agent && agents) {
			row.linkServer = agents.server;
			row.linkName = agent.name;
		}
	}

	function chosenAgent(row: RouteRow) {
		return agents?.agents.find((a) => a.id === row.linkAgent);
	}

	function agentRules(row: RouteRow): string {
		const agent = chosenAgent(row);
		if (!agent) return '';
		const rules = agent.allow.split('\n').map((l) => l.trim()).filter(Boolean).join(', ') || '—';
		return `${agent.mode === 'host' ? t('route.link_host_mode') : t('route.link_gateway_mode')} ${t('route.link_rules', { rules })}`;
	}

	function add(type: RouteRow['type']): void {
		const row = blank(type);
		if (firstOnly(type)) {
			if (type === 'wireguard') row.wireguard = wireguardProfiles[0]?.id ?? '';
			rows = [row, ...rows];
		} else {
			if (type === 'ssh') row.sessionId = '';
			if (type === 'jump') {
				row.port = '22';
				row.username = 'root';
			}
			rows = [...rows, row];
		}
		open = true;
	}

	function remove(i: number): void {
		rows = rows.filter((_, j) => j !== i);
	}

	/** A WireGuard tunnel or Reacher Link agent stays first: nothing moves
	 *  above it, it moves nowhere. */
	function canMove(i: number, by: number): boolean {
		const j = i + by;
		if (j < 0 || j >= rows.length) return false;
		return !firstOnly(rows[i].type) && !firstOnly(rows[j].type);
	}

	function move(i: number, by: number): void {
		if (!canMove(i, by)) return;
		const next = [...rows];
		[next[i], next[i + by]] = [next[i + by], next[i]];
		rows = next;
	}

	function sessionName(id: string): string {
		return sshSessions.find((s) => s.id === id)?.name ?? '?';
	}

	function stepText(r: RouteRow): string {
		if (r.type === 'wireguard') return wireguardProfiles.find((w) => w.id === r.wireguard)?.name ?? 'WireGuard';
		if (r.type === 'link') return r.linkName || t('route.step_link');
		if (r.type === 'ssh') return r.sessionId ? sessionName(r.sessionId) : t('route.step_ssh');
		if (r.type === 'jump') return r.host ? `${r.username ? `${r.username}@` : ''}${r.host}` : t('route.step_jump');
		return `${r.proxyType.toUpperCase()} ${r.host || '?'}`;
	}

	const summary = $derived(rows.length ? rows.map(stepText).join(' → ') : t('route.direct'));
</script>

<Disclosure bind:open title={t('route.title')} {summary} hint={withJumps ? `${t('route.hint')} ${t('route.hint_jumps')}` : t('route.hint')}>
	<div class="steps">
		{#each rows as row, i (i)}
			<div class="step">
				<div class="head">
					<span class="n">{i + 1}</span>
					<span class="kind">{row.type === 'wireguard' ? t('route.step_wireguard') : row.type === 'link' ? t('route.step_link') : row.type === 'proxy' ? t('route.step_proxy') : row.type === 'jump' ? t('route.step_jump') : t('route.step_ssh')}</span>
					<span class="tools">
						<button type="button" class="icon" onclick={() => move(i, -1)} disabled={disabled || !canMove(i, -1)} title={t('session.move_up')} aria-label={t('session.move_up')}>↑</button>
						<button type="button" class="icon" onclick={() => move(i, 1)} disabled={disabled || !canMove(i, 1)} title={t('session.move_down')} aria-label={t('session.move_down')}>↓</button>
						<button type="button" class="icon" onclick={() => remove(i)} {disabled} title={t('route.remove')} aria-label={t('route.remove')}>✕</button>
					</span>
				</div>
				{#if row.type === 'wireguard'}
					<select class="wide" bind:value={row.wireguard} aria-label={t('route.step_wireguard')} {disabled}>
						{#if !row.wireguard}
							<option value="" disabled>{wireguardProfiles.length ? t('route.pick_wireguard') : t('route.no_wireguard')}</option>
						{/if}
						{#each wireguardProfiles as wg (wg.id)}
							<option value={wg.id}>{wg.name}</option>
						{/each}
						{#if row.wireguard && !wireguardProfiles.some((wg) => wg.id === row.wireguard)}
							<option value={row.wireguard}>{t('wireguard.missing')}</option>
						{/if}
					</select>
					{#if !wireguardProfiles.length}
						<p class="hint">{t('route.no_wireguard_hint')}</p>
					{/if}
				{:else if row.type === 'link'}
					<select
						class="wide"
						value={row.linkAgent}
						onchange={(e) => pickAgent(row, e.currentTarget.value)}
						aria-label={t('route.step_link')}
						disabled={disabled || agentsLoading}
					>
						{#if !row.linkAgent}
							<option value="" disabled>{agentsLoading ? t('route.link_loading') : agents?.agents.length ? t('route.pick_link') : t('route.no_link')}</option>
						{/if}
						{#each agents?.agents ?? [] as agent (agent.id)}
							<option value={agent.id}>
								{agent.name} · {agent.organizationName}{agent.online ? '' : ` (${t('route.link_offline')})`}
							</option>
						{/each}
						{#if row.linkAgent && !agents?.agents.some((a) => a.id === row.linkAgent)}
							<option value={row.linkAgent}>{row.linkName || row.linkAgent}{agents ? ` (${t('route.link_missing')})` : ''}</option>
						{/if}
					</select>
					{#if agentsError}
						<p class="hint">{agentsError} <button type="button" class="link-btn" onclick={() => void loadAgents()} {disabled}>{t('route.link_retry')}</button></p>
					{:else if agents && agents.server !== row.linkServer && row.linkServer}
						<p class="hint">{t('route.link_other_server')}</p>
					{/if}
					{#if chosenAgent(row)}
						<p class="hint">{agentRules(row)}</p>
					{/if}
					<p class="hint">{t('route.link_hint')}</p>
				{:else if row.type === 'ssh'}
					<select class="wide" bind:value={row.sessionId} aria-label={t('route.step_ssh')} {disabled}>
						<option value="" disabled>{t('route.pick_session')}</option>
						<SessionOptions sessions={sshSessions} />
						{#if row.sessionId && !sshSessions.some((s) => s.id === row.sessionId)}
							<option value={row.sessionId}>{t('route.session_missing')}</option>
						{/if}
					</select>
					<p class="hint">{i === 0 ? t('route.ssh_first_hint') : t('route.ssh_hint')}</p>
				{:else if row.type === 'jump'}
					<div class="line">
						<input class="user" type="text" bind:value={row.username} placeholder={t('session.username')} aria-label={t('session.username')} autocapitalize="off" spellcheck="false" {disabled} />
						<span class="at">@</span>
						<input class="host" type="text" bind:value={row.host} placeholder="jump.example.com" aria-label={t('session.host')} autocapitalize="off" spellcheck="false" {disabled} />
						<input class="port" type="number" bind:value={row.port} placeholder="22" aria-label={t('session.port')} {disabled} />
					</div>
					<div class="line">
						<select class="type" bind:value={row.authType} aria-label={t('session.auth_password')} {disabled}>
							<option value="Password">{t('session.auth_password')}</option>
							<option value="Key">{t('session.auth_key')}</option>
							<option value="Agent">{t('session.auth_agent')}</option>
						</select>
						{#if row.authType === 'Key'}
							<input class="host" type="text" bind:value={row.keyPath} placeholder={row.keyId && !row.keyPath ? t('route.jump_imported_key') : '~/.ssh/id_ed25519'} aria-label={t('session.key_path')} autocapitalize="off" spellcheck="false" {disabled} />
						{/if}
					</div>
					{#if row.authType === 'Password'}
						<SecretRefField approvable label={t('session.password_optional')} bind:value={row.password} bind:secretRef={row.passwordRef} {disabled} onpick={(e) => { if (!row.username.trim() && e.username) row.username = e.username; }} />
					{:else if row.authType === 'Key'}
						<SecretRefField approvable label={t('session.passphrase_optional')} bind:value={row.passphrase} bind:secretRef={row.passphraseRef} {disabled} />
					{/if}
					<p class="hint">{t('route.jump_hint')}</p>
				{:else}
					<div class="line">
						<select class="type" bind:value={row.proxyType} aria-label={t('route.step_proxy')} {disabled}>
							<option value="socks5">SOCKS5</option>
							<option value="socks4">SOCKS4</option>
							<option value="http">HTTP</option>
						</select>
						<input class="host" type="text" bind:value={row.host} placeholder="proxy.example.com" aria-label={t('proxy.host')} {disabled} />
						<input class="port" type="number" bind:value={row.port} placeholder={row.proxyType === 'http' ? '8080' : '1080'} aria-label={t('session.port')} {disabled} />
					</div>
					{#if row.proxyType !== 'socks4'}
						<div class="line">
							<input class="host" type="text" bind:value={row.username} placeholder={t('proxy.username_optional')} aria-label={t('proxy.username_optional')} {disabled} />
						</div>
						<SecretRefField approvable label={t('session.password_optional')} bind:value={row.password} bind:secretRef={row.passwordRef} {disabled} onpick={(e) => { if (!row.username.trim() && e.username) row.username = e.username; }} />
					{:else}
						<div class="line">
							<input class="host" type="text" bind:value={row.username} placeholder={t('route.socks4_user')} aria-label={t('route.socks4_user')} {disabled} />
						</div>
					{/if}
				{/if}
			</div>
		{/each}
		<div class="add">
			<span class="add-label">{t('route.add')}</span>
			{#if !startsFixed}
				<button type="button" class="link-btn" onclick={() => add('wireguard')} {disabled}>+ {t('route.step_wireguard')}</button>
				<button type="button" class="link-btn" onclick={() => add('link')} {disabled}>+ {t('route.step_link')}</button>
			{/if}
			<button type="button" class="link-btn" onclick={() => add('proxy')} {disabled}>+ {t('route.step_proxy')}</button>
			{#if sshSessions.length}
				<button type="button" class="link-btn" onclick={() => add('ssh')} {disabled}>+ {t('route.step_ssh')}</button>
			{/if}
			<button type="button" class="link-btn" onclick={() => add('jump')} {disabled}>+ {t('route.step_jump')}</button>
		</div>
	</div>
</Disclosure>

<style>
	.steps {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.step {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-md, 6px);
	}

	.head,
	.line {
		display: flex;
		align-items: center;
		gap: 6px;
	}

	.n {
		width: 16px;
		text-align: center;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
		flex-shrink: 0;
	}

	.kind {
		font-size: var(--text-sm);
		font-weight: 500;
	}

	.hint {
		margin: 0;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	input[type='text'],
	input[type='number'],
	select {
		min-width: 0;
		padding: 5px 8px;
		border: 1px solid var(--color-border);
		border-radius: var(--radius-sm, 4px);
		background: var(--color-bg-input, var(--color-bg-secondary));
		color: var(--color-text-primary);
		font: inherit;
		font-size: var(--text-sm);
	}

	.wide {
		width: 100%;
	}

	.type {
		flex: 0 0 96px;
	}

	.host {
		flex: 3 1 100px;
	}

	.user {
		flex: 1 1 70px;
	}

	.at {
		color: var(--color-text-secondary);
	}

	.port {
		flex: 0 0 72px;
		width: 72px;
	}

	.tools {
		display: flex;
		margin-left: auto;
		flex-shrink: 0;
	}

	.icon {
		width: 22px;
		height: 24px;
		border: none;
		border-radius: var(--radius-sm, 4px);
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.icon:hover:not(:disabled) {
		background: var(--color-bg-hover, rgba(127, 127, 127, 0.12));
		color: var(--color-text-primary);
	}

	.icon:disabled {
		opacity: 0.3;
		cursor: default;
	}

	.add {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 12px;
	}

	.add-label {
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	.link-btn {
		padding: 2px 0;
		border: none;
		background: none;
		color: var(--color-accent);
		font: inherit;
		font-size: var(--text-sm);
		cursor: pointer;
	}

	.link-btn:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
