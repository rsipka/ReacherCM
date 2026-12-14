<!--
	A session's main settings, new or saved: name, type, address, login,
	folder, tags, notes, favourite. Everything else a saved session has
	(routes, keys, terminal options...) is kept as it is; the app edits it.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError, newId, withPassword } from './lib/edit';
	import { agents as listAgents, SshError, type Agent } from './lib/ssh';
	import { server } from './lib/auth';
	import type { Folder, Session, VaultView } from './lib/vault';

	interface Props {
		vault: VaultView;
		/** The saved session, or null for a new one. */
		session: Session | null;
		/** A new session's folder. */
		folderId?: string | null;
		/** Copy of `session` as a new one. */
		duplicate?: boolean;
		onsave: (raw: Record<string, any>, recordId: string) => Promise<void>;
		oncancel: () => void;
	}
	let { vault, session, folderId = null, duplicate = false, onsave, oncancel }: Props = $props();

	const KINDS = ['ssh', 'telnet', 'rdp', 'vnc'];
	const PORTS: Record<string, number> = { ssh: 22, telnet: 23, rdp: 3389, vnc: 5900 };

	// svelte-ignore state_referenced_locally
	const raw: Record<string, any> = session ? structuredClone($state.snapshot(session.raw)) : {};
	const auth: Record<string, any> = raw.auth_method ?? { type: 'Password' };
	// svelte-ignore state_referenced_locally
	const credentialChoices = [...vault.credentials.values()]
		.filter((c) => typeof c.id === 'string')
		.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }));
	let credentialId = $state<string>(typeof raw.credential_id === 'string' ? raw.credential_id : '');

	// svelte-ignore state_referenced_locally
	let name = $state(duplicate ? `${raw.name ?? ''} (${t('web.edit_copy')})` : (raw.name ?? ''));
	let kind = $state<string>(raw.kind ?? 'ssh');
	let host = $state<string>(raw.host ?? '');
	let port = $state<string>(raw.port ? String(raw.port) : '');
	let username = $state<string>(raw.username ?? '');
	let password = $state('');
	/** How the session's own login signs in: '' a password, an imported
	 *  key's id, '@default' (My default key) or '@kept' (a key the browser
	 *  can't pick: a file, or one kept in the session). */
	let signIn = $state<string>(auth.type === 'Key' ? (auth.key_id || '@kept') : auth.type === 'Password' ? '' : '@kept');
	// svelte-ignore state_referenced_locally
	const keys = vault.personal ? (vault.sshKeys ?? []) : [];
	let domain = $state<string>(raw.domain ?? '');
	// svelte-ignore state_referenced_locally
	let folder = $state<string>(session ? (session.folderId ?? '') : (folderId ?? ''));
	let tags = $state<string>(Array.isArray(raw.tags) ? raw.tags.join(', ') : '');
	let notes = $state<string>(raw.notes ?? '');
	let favorite = $state<boolean>(raw.favorite === true);
	/** "Connect through": the steps as saved; the page adds Link agents and
	 *  saved SSH sessions, and keeps the rest (proxies, WireGuard, typed-in
	 *  SSH servers) as they are. */
	let route = $state<Record<string, any>[]>(Array.isArray(raw.route) ? structuredClone(raw.route) : []);
	let agentList = $state<Agent[] | null>(null);
	let agentError = $state('');
	let adding = $state<'' | 'link' | 'ssh'>('');
	let busy = $state(false);
	let error = $state('');

	const otherKind = !KINDS.includes(raw.kind ?? 'ssh');
	const hasPassword = auth.type === 'Password' && !!auth.password;

	/** Folders as "Parent / Child", sorted. */
	const folderChoices = $derived.by(() => {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		const path = (f: Folder) => {
			const names: string[] = [];
			const seen = new Set<string>();
			let current: Folder | undefined = f;
			while (current && !seen.has(current.id)) {
				seen.add(current.id);
				names.unshift(current.name);
				current = current.parent_id ? byId.get(current.parent_id) : undefined;
			}
			return names.join(' / ');
		};
		return vault.folders.map((f) => ({ id: f.id, path: path(f) })).sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	});

	// svelte-ignore state_referenced_locally
	let lastKind = kind;
	/** A port that was the old type's default follows the new type. */
	function kindChanged() {
		if (Number(port) === PORTS[lastKind]) port = '';
		lastKind = kind;
	}

	const sshSessions = $derived(
		vault.sessions.filter((s) => s.kind === 'ssh' && s.id !== session?.id).sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }))
	);

	function stepLabel(step: Record<string, any>): string {
		switch (step?.type) {
			case 'link':
				return t('web.route_link', { name: step.name || step.agent });
			case 'ssh': {
				const s = vault.sessions.find((x) => x.id === step.session_id);
				return t('web.route_ssh', { name: s?.name ?? t('web.route_missing') });
			}
			case 'jump':
				return t('web.route_jump', { host: `${step.username ? `${step.username}@` : ''}${step.host}:${step.port ?? 22}` });
			case 'proxy':
				return t('web.route_proxy', { host: `${step.host ?? ''}:${step.port ?? ''}` });
			case 'wireguard':
				return t('web.route_wireguard');
			default:
				return String(step?.type ?? '?');
		}
	}

	async function startAdd(what: 'link' | 'ssh') {
		adding = what;
		if (what === 'link' && !agentList) {
			agentError = '';
			try {
				agentList = await listAgents();
			} catch (e) {
				agentError = e instanceof SshError ? t(e.key, e.params) : t('web.edit_failed');
				agentList = [];
			}
		}
	}

	function addLink(agent: Agent) {
		// Only first: the agent is where the route starts.
		route = [{ type: 'link', server: server(), agent: agent.id, name: agent.name }, ...route.filter((s) => s.type !== 'link' && s.type !== 'wireguard')];
		adding = '';
	}

	function addSsh(id: string) {
		if (!id) return;
		route = [...route, { type: 'ssh', session_id: id }];
		adding = '';
	}

	function moveStep(i: number, by: number) {
		const j = i + by;
		if (j < 0 || j >= route.length) return;
		const next = [...route];
		[next[i], next[j]] = [next[j], next[i]];
		// A Link agent or WireGuard tunnel stays first.
		if (['link', 'wireguard'].includes(next[j]?.type) && j !== 0) return;
		if (['link', 'wireguard'].includes(next[i]?.type) && i !== 0) return;
		route = next;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (!name.trim()) {
			error = t('web.edit_name_required');
			return;
		}
		let out: Record<string, any> = { ...raw };
		const fresh = !session || duplicate;
		if (fresh) {
			out.id = newId();
			delete out.host_keys;
			delete out.host_keys_removed;
			delete out.password_history;
			// A shared vault's items say which vault they are in; the personal
			// vault's do not.
			if (vault.personal) delete out.vault_id;
			else out.vault_id = vault.id;
		}
		out.name = name.trim();
		if (!otherKind) {
			if (kind === 'ssh') delete out.kind;
			else out.kind = kind;
		}
		out.host = host.trim();
		const p = Number(port);
		out.port = Number.isInteger(p) && p > 0 && p < 65536 ? p : (PORTS[kind] ?? out.port ?? 22);
		out.username = username.trim();
		if (kind === 'rdp' && domain.trim()) out.domain = domain.trim();
		else delete out.domain;
		out.folder_id = folder || null;
		out.tags = [...new Set(tags.split(',').map((x) => x.trim()).filter(Boolean))];
		if (notes.trim()) out.notes = notes;
		else delete out.notes;
		if (favorite) out.favorite = true;
		else delete out.favorite;

		if (credentialId) {
			out.credential_id = credentialId;
		} else {
			delete out.credential_id;
			if (signIn === '') out = withPassword(out, password, fresh, true);
			else if (signIn !== '@kept') {
				const keep = auth.type === 'Key' && auth.key_id === signIn && auth.passphrase ? { passphrase: auth.passphrase } : {};
				out.auth_method = { type: 'Key', key_id: signIn, ...keep };
			} else if (!out.auth_method) out.auth_method = { type: 'Password' };
		}
		if (route.length) out.route = $state.snapshot(route);
		else delete out.route;
		if (!Array.isArray(out.tags)) out.tags = [];

		busy = true;
		try {
			await onsave(out, fresh ? out.id : (session?.recordId ?? out.id));
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

<form class="editor card" onsubmit={save}>
	<h2>{session && !duplicate ? t('web.edit_title', { name: session.name }) : t('web.edit_title_new')}</h2>
	<p class="muted">{vault.name || t('web.vault_unnamed')}{vault.organization ? ` · ${vault.organization}` : ''}</p>
	<div class="grid">
		<label>
			<span>{t('web.edit_name')}</span>
			<input bind:value={name} required />
		</label>
		<label>
			<span>{t('web.edit_kind')}</span>
			{#if otherKind}
				<input value={t('web.edit_other_kind', { kind: String(raw.kind).toUpperCase() })} disabled />
			{:else}
				<select bind:value={kind} onchange={kindChanged}>
					{#each KINDS as k (k)}<option value={k}>{k.toUpperCase()}</option>{/each}
				</select>
			{/if}
		</label>
		<label class="wide">
			<span>{t('web.edit_host')}</span>
			<input bind:value={host} autocomplete="off" spellcheck="false" />
		</label>
		<label>
			<span>{t('web.edit_port')}</span>
			<input bind:value={port} inputmode="numeric" placeholder={String(PORTS[kind] ?? '')} />
		</label>
		<label>
			<span>{t('web.edit_username')}</span>
			<input bind:value={username} autocomplete="off" spellcheck="false" />
		</label>
		{#if kind === 'rdp'}
			<label>
				<span>{t('web.edit_domain')}</span>
				<input bind:value={domain} autocomplete="off" spellcheck="false" />
			</label>
		{/if}
		<label class="wide">
			<span>{t('web.edit_login')}</span>
			<select bind:value={credentialId}>
				<option value="">{t('web.edit_own_login')}</option>
				{#each credentialChoices as c (c.id)}<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>{/each}
				{#if credentialId && !vault.credentials.has(credentialId)}<option value={credentialId}>{t('web.edit_credential_missing')}</option>{/if}
			</select>
		</label>
		{#if credentialId}
			<!-- The saved credential's own login is used. -->
		{:else}
			<label class="wide">
				<span>{t('web.cred_login')}</span>
				<select bind:value={signIn}>
					<option value="">{t('web.edit_password')}</option>
					{#if signIn === '@kept'}<option value="@kept">{t('web.cred_key_kept')}</option>{/if}
					{#each keys as k (k.id)}<option value={k.id}>{t('web.cred_key', { name: k.name })}</option>{/each}
					<option value="@default">{t('web.cred_default_key')}</option>
					{#if signIn && !['@kept', '@default'].includes(signIn) && !keys.some((k) => k.id === signIn)}
						<option value={signIn}>{t('web.cred_key_missing')}</option>
					{/if}
				</select>
			</label>
			{#if signIn === ''}
				<label class="wide">
					<span>{t('web.edit_password')}</span>
					<input type="password" bind:value={password} autocomplete="new-password" placeholder={hasPassword ? t('web.edit_password_keep') : ''} />
				</label>
			{/if}
		{/if}
		<div class="wide route">
			<span class="label">{t('web.route_title')}</span>
			{#if route.length === 0}<p class="muted small">{t('web.route_direct')}</p>{/if}
			{#each route as step, i (i)}
				<div class="step">
					<span class="step-name">{i + 1}. {stepLabel(step)}</span>
					<button type="button" onclick={() => moveStep(i, -1)} disabled={i === 0} aria-label={t('web.route_up')}>↑</button>
					<button type="button" onclick={() => moveStep(i, 1)} disabled={i === route.length - 1} aria-label={t('web.route_down')}>↓</button>
					<button type="button" onclick={() => (route = route.filter((_, k) => k !== i))} aria-label={t('web.route_remove')}>×</button>
				</div>
			{/each}
			{#if adding === 'link'}
				{#if agentError}<p class="error small">{agentError}</p>{/if}
				{#if agentList === null}<p class="muted small">{t('web.loading')}</p>{/if}
				{#each agentList ?? [] as a (a.id)}
					<button type="button" class="pick" onclick={() => addLink(a)}>{a.name}{a.organization_name ? ` · ${a.organization_name}` : ''}{a.online ? '' : ` · ${t('web.route_offline')}`}</button>
				{/each}
				<button type="button" class="link" onclick={() => (adding = '')}>{t('web.cancel')}</button>
			{:else if adding === 'ssh'}
				<select onchange={(e) => addSsh(e.currentTarget.value)}>
					<option value="">{t('web.route_pick_ssh')}</option>
					{#each sshSessions as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
				</select>
				<button type="button" class="link" onclick={() => (adding = '')}>{t('web.cancel')}</button>
			{:else}
				<div class="row">
					<button type="button" onclick={() => startAdd('link')}>{t('web.route_add_link')}</button>
					<button type="button" onclick={() => startAdd('ssh')}>{t('web.route_add_ssh')}</button>
				</div>
			{/if}
		</div>
		<label class="wide">
			<span>{t('web.edit_folder')}</span>
			<select bind:value={folder}>
				<option value="">{t('web.edit_no_folder')}</option>
				{#each folderChoices as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
			</select>
		</label>
		<label class="wide">
			<span>{t('web.edit_tags')}</span>
			<input bind:value={tags} placeholder={t('web.edit_tags_hint')} />
		</label>
		<label class="wide">
			<span>{t('web.edit_notes')}</span>
			<textarea rows="3" bind:value={notes}></textarea>
		</label>
		<label class="check wide">
			<input type="checkbox" bind:checked={favorite} />
			<span>{t('web.edit_favorite')}</span>
		</label>
	</div>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="row">
		<button class="primary" type="submit" disabled={busy}>{busy ? t('web.edit_saving') : t('web.edit_save')}</button>
		<button type="button" onclick={oncancel} disabled={busy}>{t('web.cancel')}</button>
	</div>
</form>

<style>
	.editor {
		max-width: 620px;
		margin: 0 auto;
		align-items: stretch;
	}
	.grid {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 10px 14px;
	}
	.wide {
		grid-column: 1 / -1;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--text-2);
	}
	label.check {
		flex-direction: row;
		align-items: center;
		gap: 8px;
		color: inherit;
		font-size: 13px;
	}
	input:not([type='checkbox']),
	select,
	textarea {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
	}
	textarea {
		resize: vertical;
	}
	input[type='checkbox'] {
		width: auto;
	}
	h2 {
		margin: 0;
	}
	p {
		margin: 0;
	}
	.row {
		display: flex;
		gap: 8px;
	}
	.route {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 13px;
	}
	.route .label {
		font-size: 12px;
		color: var(--text-2);
	}
	.step {
		display: flex;
		align-items: center;
		gap: 4px;
		border: 1px solid var(--border);
		border-radius: 6px;
		padding: 3px 3px 3px 8px;
	}
	.step-name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.step button {
		padding: 2px 8px;
	}
	.pick {
		text-align: left;
	}
	.small {
		font-size: 12px;
	}
	@media (max-width: 560px) {
		.grid {
			grid-template-columns: 1fr;
		}
	}
</style>
