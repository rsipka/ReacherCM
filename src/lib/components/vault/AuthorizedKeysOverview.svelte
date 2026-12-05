<!--
	The authorized keys of many servers in one window. Pick saved SSH
	sessions, by hand, by folder or by tag; each is logged in to the way its
	session logs in (no tab, nothing asked), its authorized_keys files are read
	for that login user, and the connection is closed again. Nothing on a
	server is changed by reading.

	The results show three ways: by key (which servers each key is on), by
	server (every line, as the single-server dialog shows it), and as a table
	of keys against servers. Copy and Remove… are the same as in the
	single-server dialog; Remove… starts with the servers the key was seen on.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { sessionList, sessionListFolders, sessionKind, type SessionConfig, type Folder } from '#lib/ipc/sessions.js';
	import { sshConnect, sshDisconnect } from '#lib/ipc/ssh.js';
	import { sshAuthorizedKeysRead, sshAuthorizedKeysReadAll, sshKeyList, type AuthorizedKeyEntry, type StoredKeyInfo } from '#lib/ipc/sshkeys.js';
	import { sessionHost } from '#lib/sessions/key-deploy.js';
	import { countTags, hasTag } from '#lib/sessions/tags.js';
	import {
		algoLabel,
		entryCount,
		groupKeys,
		keyName,
		overviewCounts,
		publicLine,
		removeUserFor,
		spotKey,
		spotsRead,
		vaultKeyFor,
		type KeyGroup,
		type ServerRead,
		type Spot
	} from '#lib/sessions/authorized-overview.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import TagMarkers from '#lib/components/tags/TagMarkers.svelte';
	import SshKeyDeploy from './SshKeyDeploy.svelte';

	interface Props {
		/** Sessions to start with. */
		initial?: string[];
		/** Read them at once instead of showing the picker first. */
		autoRead?: boolean;
		/** Shown in the title, e.g. the tag the sessions came from. */
		label?: string;
		onclose: () => void;
	}
	let { initial = [], autoRead = false, label, onclose }: Props = $props();
	/** The title names where the sessions came from until others are picked. */
	let titled = $state(true);

	const PARALLEL = 4;

	let sessions = $state<SessionConfig[]>([]);
	let folders = $state<Folder[]>([]);
	let keys = $state<StoredKeyInfo[]>([]);
	let loading = $state(true);
	let query = $state('');
	let chosen = $state<string[]>([]);
	let phase = $state<'pick' | 'read'>('pick');
	let servers = $state<ServerRead[]>([]);
	let running = $state(false);
	let cancelled = false;
	let view = $state<'keys' | 'servers' | 'table'>('keys');
	let onlyForeign = $state(false);
	/** Read every user's keys, where root or passwordless sudo allows. */
	let allUsers = $state(false);
	let expanded = $state<string[]>([]);
	let removing = $state<{ key?: StoredKeyInfo; foreign?: { line: string; label: string }; preselect: string[]; user: string | null } | null>(null);

	onMount(async () => {
		try {
			const [s, f, k] = await Promise.all([sessionList(), sessionListFolders().catch(() => []), sshKeyList().catch(() => [])]);
			sessions = s.filter((x) => sessionKind(x) === 'ssh');
			folders = f;
			keys = k;
			chosen = initial.filter((id) => sessions.some((x) => x.id === id));
		} finally {
			loading = false;
		}
		if (autoRead && chosen.length) void read();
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

	let tags = $derived(countTags(sessions.map((s) => s.tags)));

	let groups = $derived.by(() => {
		const q = query.trim().toLowerCase();
		const shown = sessions.filter(
			(s) =>
				!q ||
				s.name.toLowerCase().includes(q) ||
				s.host.toLowerCase().includes(q) ||
				folderPath(s.folder_id).toLowerCase().includes(q) ||
				(s.tags ?? []).some((x) => x.toLowerCase().includes(q))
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

	function toggle(ids: string[], on: boolean): void {
		chosen = on ? [...new Set([...chosen, ...ids])] : chosen.filter((x) => !ids.includes(x));
	}

	function tagIds(tag: string): string[] {
		return sessions.filter((s) => hasTag(s.tags, tag)).map((s) => s.id);
	}

	function toggleTag(tag: string): void {
		const ids = tagIds(tag);
		toggle(ids, !ids.every((id) => chosen.includes(id)));
	}

	function rowFor(s: SessionConfig): ServerRead {
		const a = s.auth_method;
		return {
			id: s.id,
			name: s.name,
			address: s.username ? `${s.username}@${s.host}` : s.host,
			login: s.username || undefined,
			loginKeyId: a.type === 'Key' ? a.key_id : undefined,
			state: 'waiting'
		};
	}

	/** Log in the way the session does, read, log out. */
	async function readOne(row: ServerRead): Promise<void> {
		const s = sessions.find((x) => x.id === row.id);
		row.reports = undefined;
		row.supported = row.via = undefined;
		row.reason = row.detail = undefined;
		const h = s ? sessionHost(s) : null;
		if (!h?.params) {
			row.state = 'skipped';
			row.reason = `sshkeys.deploy_blocked_${h?.blocked ?? 'no_saved_login'}`;
			return;
		}
		row.state = 'reading';
		const id = crypto.randomUUID();
		try {
			await sshConnect({ ...h.params, id });
		} catch (e) {
			row.state = 'failed';
			row.reason = 'sshkeys.overview_fail_connect';
			row.detail = String(e);
			return;
		}
		try {
			if (allUsers) {
				const all = await sshAuthorizedKeysReadAll(id);
				if (!all.supported) row.supported = false;
				else if (all.via) {
					row.supported = true;
					row.via = all.via;
					row.reports = all.users;
				} else {
					// No root here: the login user's own files, as without the switch.
					const own = await sshAuthorizedKeysRead(id);
					row.supported = own.supported;
					row.via = 'own';
					row.reports = [own];
				}
			} else {
				const own = await sshAuthorizedKeysRead(id);
				row.supported = own.supported;
				row.reports = [own];
			}
			row.state = 'done';
		} catch (e) {
			row.state = 'failed';
			row.reason = 'sshkeys.overview_fail_read';
			row.detail = String(e);
		} finally {
			void sshDisconnect(id).catch(() => {});
		}
	}

	async function readRows(which: ServerRead[]): Promise<void> {
		if (!which.length) return;
		running = true;
		cancelled = false;
		for (const r of which) {
			r.state = 'waiting';
			r.reports = undefined;
		}
		const queue = [...which];
		const worker = async () => {
			while (queue.length && !cancelled) await readOne(queue.shift()!);
		};
		await Promise.all(Array.from({ length: Math.min(PARALLEL, which.length) }, worker));
		running = false;
	}

	async function read(): Promise<void> {
		const picked = sessions.filter((s) => chosen.includes(s.id)).sort((a, b) => a.name.localeCompare(b.name));
		servers = picked.map(rowFor);
		phase = 'read';
		expanded = [];
		// Fresh copies of the vault keys, in case one was added meanwhile.
		keys = await sshKeyList().catch(() => keys);
		await readRows(servers);
	}

	function stop(): void {
		cancelled = true;
	}

	function close(): void {
		stop();
		onclose();
	}

	let keyGroups = $derived(groupKeys(servers, keys));
	let shownGroups = $derived(onlyForeign ? keyGroups.filter((g) => !g.vault) : keyGroups);
	let counts = $derived(overviewCounts(servers, keyGroups));
	let readServers = $derived(servers.filter((s) => s.state === 'done' && s.supported));
	/** Each user read on each server: the table's columns. */
	let spots = $derived(spotsRead(servers));
	/** Users other than the login one were read somewhere: name them. */
	let manyUsers = $derived(servers.some((s) => s.via === 'root' || s.via === 'sudo'));
	let done = $derived(servers.filter((s) => s.state !== 'waiting' && s.state !== 'reading').length);

	function serverName(id: string): string {
		return servers.find((s) => s.id === id)?.name ?? id;
	}

	function placesOn(g: KeyGroup, serverId: string, user?: string): string {
		return g.places
			.filter((p) => p.serverId === serverId && (user === undefined || p.user === user))
			.map((p) => `${p.file}:${p.line}`)
			.join('\n');
	}

	/** This key is how the session logs in to that server (as that user). */
	function isLoginKey(g: KeyGroup, serverId: string, user?: string): boolean {
		const s = servers.find((x) => x.id === serverId);
		return !!g.vault && s?.loginKeyId === g.vault.id && (user === undefined || !s.login || s.login === user);
	}

	function spotLabel(sp: Spot): string {
		return manyUsers ? `${sp.user}@${serverName(sp.serverId)}` : serverName(sp.serverId);
	}

	function status(s: ServerRead): string {
		if (s.state === 'waiting') return t('sshkeys.deploy_state_waiting');
		if (s.state === 'reading') return t('sshkeys.overview_reading');
		if (s.state === 'skipped') return `${t('sshkeys.deploy_result_skipped')}: ${t(s.reason ?? '')}`;
		if (s.state === 'failed') return t(s.reason ?? 'sshkeys.overview_fail_read');
		if (!s.supported) return t('sshkeys.overview_unsupported');
		if (s.via === 'root' || s.via === 'sudo') {
			return t('sshkeys.overview_server_users', { users: String(s.reports?.length ?? 0), count: String(entryCount(s.reports)), via: s.via });
		}
		const line = t('sshkeys.overview_server_count', { user: s.reports?.[0]?.user ?? s.login ?? '?', count: String(entryCount(s.reports)) });
		return s.via === 'own' ? `${line} · ${t('sshkeys.overview_own_only')}` : line;
	}

	async function copy(line: string | null): Promise<void> {
		if (!line) return;
		await writeText(line);
		addToast(t('sshkeys.public_copied'), 'success');
	}

	function groupLine(g: KeyGroup): string | null {
		return publicLine({ key: g.key, comment: g.comments[0] ?? null });
	}

	function removeGroup(g: KeyGroup): void {
		const line = groupLine(g);
		if (!line) return;
		const user = removeUserFor(g, servers);
		removing = g.vault ? { key: g.vault, preselect: [...g.servers], user } : { foreign: { line, label: keyName(g) }, preselect: [...g.servers], user };
	}

	function removeEntry(serverId: string, owner: string | null, e: AuthorizedKeyEntry): void {
		const line = publicLine(e);
		if (!line) return;
		const own = vaultKeyFor(e, keys);
		const server = servers.find((s) => s.id === serverId);
		const user = owner && owner !== server?.login ? owner : null;
		// The servers where this key is under the same user.
		const g = keyGroups.find((x) => x.id === (e.fingerprint ?? e.key));
		const same = g ? [...new Set(g.places.filter((p) => (user ? p.user === user : servers.find((s) => s.id === p.serverId)?.login === p.user)).map((p) => p.serverId))] : [];
		const preselect = same.length ? same : [serverId];
		removing = own
			? { key: own, preselect, user }
			: { foreign: { line, label: e.comment || e.fingerprint || line.slice(0, 24) }, preselect, user };
	}

	/** After a removal, read the servers it touched again. */
	function afterRemove(): void {
		const ids = removing?.preselect ?? [];
		removing = null;
		void readRows(servers.filter((s) => ids.includes(s.id)));
	}

	function badge(g: Pick<KeyGroup, 'vault'>, loginHere: boolean): { text: string; own: boolean } {
		if (!g.vault) return { text: t('sshkeys.match_unknown'), own: false };
		return { text: loginHere ? t('sshkeys.match_session', { name: g.vault.name }) : t('sshkeys.match_yours', { name: g.vault.name }), own: true };
	}

	function toggleOpen(id: string): void {
		expanded = expanded.includes(id) ? expanded.filter((x) => x !== id) : [...expanded, id];
	}
</script>

<Modal open title={label && titled ? t('sshkeys.overview_title_on', { name: label }) : t('sshkeys.overview_title')} maxWidth="880px" fullOnPhone onclose={close}>
	{#if phase === 'pick'}
		<div class="body">
			<p class="note">{t('sshkeys.overview_intro')}</p>
			{#if tags.length > 0}
				<section>
					<span class="field-label">{t('sshkeys.overview_by_tag')}</span>
					<div class="tag-row">
						{#each tags as tag (tag.name)}
							{@const ids = tagIds(tag.name)}
							<button class="tag-chip" class:on={ids.every((id) => chosen.includes(id))} onclick={() => toggleTag(tag.name)} type="button">
								<TagMarkers tags={[tag.name]} />
								<span>{tag.name}</span>
								<span class="count">{tag.count}</span>
							</button>
						{/each}
					</div>
				</section>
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
									<TagMarkers tags={s.tags} vaultId={s.vault_id ?? null} />
									<span class="host">{s.username ? `${s.username}@` : ''}{s.host}</span>
									{#if h.blocked}<span class="warn-dot" title={t(`sshkeys.deploy_blocked_${h.blocked}`)}>!</span>{/if}
								</label>
							{/each}
						{/each}
					{/if}
				</div>
			</section>
			<label class="check"><input type="checkbox" bind:checked={allUsers} /> <span>{t('sshkeys.overview_all_users')}</span></label>
			<p class="note">{t('sshkeys.overview_all_users_hint')}</p>
			<p class="note">{t('sshkeys.overview_how')}</p>
		</div>
	{:else}
		<div class="body">
			<p class="summary">
				{#if running}
					{t('sshkeys.overview_progress', { done: String(done), total: String(servers.length) })}
				{:else}
					{t('sshkeys.overview_summary', {
						read: String(counts.read),
						total: String(servers.length),
						keys: String(counts.keys),
						foreign: String(counts.foreign)
					})}
					{#if counts.failed + counts.skipped > 0}
						{t('sshkeys.overview_not_read', { count: String(counts.failed + counts.skipped) })}
					{/if}
				{/if}
			</p>
			<div class="toolbar">
				<div class="seg" role="tablist">
					<button role="tab" aria-selected={view === 'keys'} class:on={view === 'keys'} onclick={() => (view = 'keys')}>{t('sshkeys.overview_view_keys')}</button>
					<button role="tab" aria-selected={view === 'servers'} class:on={view === 'servers'} onclick={() => (view = 'servers')}>{t('sshkeys.overview_view_servers')}</button>
					<button role="tab" aria-selected={view === 'table'} class:on={view === 'table'} onclick={() => (view = 'table')}>{t('sshkeys.overview_view_table')}</button>
				</div>
				{#if view !== 'servers'}
					<label class="check small"><input type="checkbox" bind:checked={onlyForeign} /> <span>{t('sshkeys.overview_only_foreign')}</span></label>
				{/if}
			</div>

			{#if view === 'keys'}
				<div class="scroll">
					{#if shownGroups.length === 0 && !running}
						<p class="note">{t('sshkeys.overview_no_keys')}</p>
					{/if}
					{#each shownGroups as g (g.id)}
						{@const b = badge(g, false)}
						<div class="entry" class:unknown={!g.vault}>
							<div class="entry-main">
								<span class="algo">{algoLabel(g)}</span>
								<span class="comment" title={g.comments.join('\n')}>{keyName(g)}</span>
								<span class="chip" class:own={b.own}>{b.text}</span>
								<span class="spread">{t('sshkeys.overview_on_servers', { count: String(g.servers.length), total: String(readServers.length) })}</span>
								<button class="link" onclick={() => void copy(groupLine(g))} disabled={!g.key}>{t('common.copy')}</button>
								<button class="link" onclick={() => removeGroup(g)} disabled={!g.key || running}>{t('sshkeys.remove_short')}</button>
							</div>
							<div class="entry-sub mono">{g.fingerprint ?? ''}</div>
							{#if g.vault && g.comments.length > 0}
								<div class="entry-sub" title={g.comments.join('\n')}>{g.comments.join(' · ')}</div>
							{/if}
							<div class="places">
								{#each g.spots as sp (spotKey(sp))}
									<span class="place" class:login={isLoginKey(g, sp.serverId, sp.user)} title={placesOn(g, sp.serverId, sp.user)}>{spotLabel(sp)}</span>
								{/each}
							</div>
						</div>
					{/each}
				</div>
			{:else if view === 'servers'}
				<div class="scroll">
					{#each servers as s (s.id)}
						{@const n = entryCount(s.reports)}
						<div class="server" data-state={s.state}>
							<button class="server-head" onclick={() => toggleOpen(s.id)} disabled={!n && !s.detail && !(s.reports ?? []).some((r) => r.warnings.length)} aria-expanded={expanded.includes(s.id)}>
								<span class="caret">{expanded.includes(s.id) ? '▾' : '▸'}</span>
								<span class="name">{s.name}</span>
								<span class="host">{s.address}</span>
								<span class="status" class:bad={s.state === 'failed' || s.state === 'skipped'} title={status(s)}>{status(s)}</span>
							</button>
							{#if expanded.includes(s.id)}
								<div class="server-body">
									{#if s.detail}<p class="error mono">{s.detail}</p>{/if}
									{#if s.reports?.[0]?.keysCommand}<p class="warn">{t('sshkeys.authorized_command', { command: s.reports[0].keysCommand })}</p>{/if}
									{#each s.reports ?? [] as report, ri (ri)}
									{#if s.via === 'root' || s.via === 'sudo'}<div class="user-head">{report.user ?? '?'}</div>{/if}
									{#each report.warnings as w (w)}<p class="warn">{w}</p>{/each}
									{#each report.files as file (file.path)}
										<div class="file-head">
											<span class="mono path">{file.path}</span>
											{#if file.mode}<span class="mode mono">{file.mode}</span>{/if}
											{#if !file.exists}<span class="note">{t('sshkeys.authorized_missing')}</span>
											{:else if !file.readable}<span class="warn">{t('sshkeys.authorized_unreadable')}</span>
											{:else if file.entries.length === 0}<span class="note">{t('sshkeys.authorized_empty')}</span>{/if}
										</div>
										{#each file.warnings as w (w)}<p class="warn">{w}</p>{/each}
										{#each file.entries as e (e.line)}
											{@const own = vaultKeyFor(e, keys)}
											{@const b = badge({ vault: own }, !!own && own.id === s.loginKeyId && (!s.login || report.user === s.login))}
											<div class="entry" class:unknown={!own}>
												<div class="entry-main">
													<span class="line mono">{e.line}</span>
													<span class="algo">{algoLabel(e)}</span>
													<span class="comment" title={e.comment ?? ''}>{e.comment ?? t('sshkeys.no_comment')}</span>
													<span class="chip" class:own={b.own}>{b.text}</span>
													<button class="link" onclick={() => void copy(publicLine(e))} disabled={!e.key}>{t('common.copy')}</button>
													<button class="link" onclick={() => removeEntry(s.id, report.user, e)} disabled={!e.key || running}>{t('sshkeys.remove_short')}</button>
												</div>
												<div class="entry-sub mono">{e.fingerprint ?? ''}</div>
												{#if e.options}<div class="entry-sub mono" title={e.options}>{e.options}</div>{/if}
												{#each e.warnings as w (w)}<div class="entry-warn">{w}</div>{/each}
											</div>
										{/each}
									{/each}
									{/each}
								</div>
							{/if}
						</div>
					{/each}
				</div>
			{:else}
				<div class="table-wrap">
					{#if shownGroups.length === 0 || spots.length === 0}
						<p class="note">{t('sshkeys.overview_no_keys')}</p>
					{:else}
						<table class="matrix">
							<thead>
								<tr>
									<th class="key-col">{t('sshkeys.overview_col_key')}</th>
									{#each spots as sp (spotKey(sp))}
										<th class="srv" title={`${spotLabel(sp)}\n${servers.find((x) => x.id === sp.serverId)?.address ?? ''}`}><span>{spotLabel(sp)}</span></th>
									{/each}
								</tr>
							</thead>
							<tbody>
								{#each shownGroups as g (g.id)}
									<tr class:unknown={!g.vault}>
										<th class="key-col" title={`${algoLabel(g)}\n${g.fingerprint ?? ''}\n${g.comments.join('\n')}`}>
											<span class="key-name">{keyName(g)}</span>
											{#if !g.vault}<span class="foreign-mark" title={t('sshkeys.match_unknown')}>?</span>{/if}
										</th>
										{#each spots as sp (spotKey(sp))}
											{@const where = placesOn(g, sp.serverId, sp.user)}
											<td class:has={!!where} class:login={!!where && isLoginKey(g, sp.serverId, sp.user)} title={where ? `${spotLabel(sp)}\n${where}` : ''}>{where ? '●' : ''}</td>
										{/each}
									</tr>
								{/each}
							</tbody>
						</table>
					{/if}
				</div>
				<p class="note">{t('sshkeys.overview_table_hint')}</p>
			{/if}
		</div>
	{/if}
	{#snippet actions()}
		{#if phase === 'pick'}
			<Button variant="ghost" onclick={close}>{t('common.cancel')}</Button>
			<Button variant="primary" disabled={chosen.length === 0 || loading} onclick={() => void read()}>{t('sshkeys.overview_read', { count: String(chosen.length) })}</Button>
		{:else}
			<Button variant="ghost" disabled={running} onclick={() => { phase = 'pick'; titled = false; }}>{t('sshkeys.overview_change')}</Button>
			{#if running}
				<Button variant="ghost" onclick={stop}>{t('sshkeys.overview_stop')}</Button>
			{:else}
				<Button variant="ghost" onclick={() => void readRows(servers)}>{t('sshkeys.authorized_reload')}</Button>
			{/if}
			<Button variant="primary" onclick={close}>{t('common.close')}</Button>
		{/if}
	{/snippet}
</Modal>

{#if removing}
	<SshKeyDeploy mode="remove" key={removing.key} foreign={removing.foreign} preselect={removing.preselect} presetUser={removing.user ?? undefined} onclose={afterRemove} />
{/if}

<style>
	.body {
		display: flex;
		flex-direction: column;
		gap: 12px;
		min-width: 0;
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

	.note,
	.summary,
	.warn,
	.error {
		margin: 0;
		font-size: 0.8125rem;
		line-height: 1.45;
		color: var(--color-text-secondary);
	}

	.summary {
		color: var(--color-text-primary);
	}

	.warn,
	.entry-warn {
		color: var(--color-warning, #d97706);
		font-size: 0.75rem;
	}

	.error {
		color: var(--color-danger);
		font-size: 0.75rem;
		white-space: pre-wrap;
		word-break: break-word;
	}

	.mono {
		font-family: var(--font-mono, monospace);
	}

	.tag-row {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.tag-chip {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		padding: 2px 8px;
		border: 1px solid var(--color-border);
		border-radius: 12px;
		background: none;
		color: var(--color-text-primary);
		font-size: 0.75rem;
		cursor: pointer;
	}

	.tag-chip.on {
		border-color: var(--color-accent);
		color: var(--color-accent);
	}

	.tag-chip .count {
		color: var(--color-text-secondary);
		font-size: 0.6875rem;
	}

	.list {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 320px;
		overflow-y: auto;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 8px;
	}

	.check {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
	}

	.check.small {
		font-size: 0.75rem;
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

	.warn-dot {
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

	.toolbar {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		flex-wrap: wrap;
	}

	.seg {
		display: inline-flex;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		overflow: hidden;
	}

	.seg button {
		border: none;
		background: none;
		padding: 4px 12px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		cursor: pointer;
	}

	.seg button + button {
		border-left: 1px solid var(--color-border);
	}

	.seg button.on {
		background: var(--color-accent);
		color: var(--color-bg-primary, #fff);
	}

	.scroll {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}

	.entry {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 6px 8px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
		min-width: 0;
	}

	.entry-main {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		flex-wrap: wrap;
	}

	.line {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		min-width: 1.5em;
	}

	.algo {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-primary);
		white-space: nowrap;
	}

	.comment {
		flex: 1 1 120px;
		min-width: 0;
		font-size: 0.75rem;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.chip {
		padding: 0 6px;
		border-radius: 8px;
		border: 1px solid var(--color-border);
		font-size: 0.6875rem;
		line-height: 16px;
		color: var(--color-text-secondary);
		white-space: nowrap;
	}

	.chip.own {
		border-color: var(--color-accent);
		color: var(--color-accent);
	}

	.spread {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		white-space: nowrap;
	}

	.link {
		border: none;
		background: none;
		color: var(--color-accent);
		font-size: 0.75rem;
		cursor: pointer;
		padding: 0;
	}

	.link:disabled {
		opacity: 0.5;
		cursor: default;
	}

	.entry-sub {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.places {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-top: 2px;
	}

	.place {
		padding: 0 6px;
		border-radius: 4px;
		background: var(--color-bg-secondary, rgba(127, 127, 127, 0.12));
		font-size: 0.6875rem;
		line-height: 18px;
		color: var(--color-text-primary);
	}

	.place.login {
		outline: 1px solid var(--color-accent);
	}

	.server {
		border: 1px solid var(--color-border);
		border-radius: 6px;
		min-width: 0;
	}

	.server-head {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 6px 8px;
		border: none;
		background: none;
		text-align: left;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
		min-width: 0;
	}

	.server-head:disabled {
		cursor: default;
	}

	.caret {
		width: 10px;
		color: var(--color-text-secondary);
		font-size: 0.6875rem;
	}

	.server-head:disabled .caret {
		visibility: hidden;
	}

	.server-head .name {
		font-weight: 600;
		flex-shrink: 0;
		max-width: 40%;
	}

	.status {
		flex-shrink: 0;
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.status.bad {
		color: var(--color-warning, #d97706);
	}

	.server-body {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 0 8px 8px 26px;
		min-width: 0;
	}

	.user-head {
		margin-top: 6px;
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-accent);
	}

	.file-head {
		display: flex;
		gap: 8px;
		align-items: baseline;
		min-width: 0;
		margin-top: 4px;
	}

	.path {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--color-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mode {
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	.table-wrap {
		overflow: auto;
		max-height: 60vh;
		border: 1px solid var(--color-border);
		border-radius: 6px;
	}

	.matrix {
		border-collapse: collapse;
		font-size: 0.75rem;
	}

	.matrix th,
	.matrix td {
		border-bottom: 1px solid var(--color-border);
		padding: 3px 6px;
	}

	.matrix thead th {
		position: sticky;
		top: 0;
		z-index: 1;
		background: var(--color-bg-elevated);
	}

	.matrix .srv {
		vertical-align: bottom;
		height: 110px;
		min-width: 26px;
		padding: 4px 2px;
		font-weight: 500;
		color: var(--color-text-secondary);
	}

	.matrix .srv span {
		display: inline-block;
		writing-mode: vertical-rl;
		transform: rotate(180deg);
		max-height: 104px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.matrix .key-col {
		position: sticky;
		left: 0;
		background: var(--color-bg-elevated);
		text-align: left;
		font-weight: 500;
		max-width: 220px;
		min-width: 140px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--color-text-primary);
	}

	.matrix thead .key-col {
		z-index: 2;
		vertical-align: bottom;
		color: var(--color-text-secondary);
	}

	.key-name {
		display: inline-block;
		max-width: 190px;
		overflow: hidden;
		text-overflow: ellipsis;
		vertical-align: bottom;
	}

	.foreign-mark {
		margin-left: 4px;
		color: var(--color-warning, #d97706);
		font-weight: 700;
	}

	.matrix td {
		text-align: center;
		color: var(--color-text-secondary);
	}

	.matrix td.has {
		color: var(--color-text-primary);
	}

	.matrix td.login {
		color: var(--color-accent);
	}
</style>
