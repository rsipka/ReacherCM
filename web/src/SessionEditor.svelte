<!--
	A session's main settings, new or saved: name, type, address, login,
	folder, tags, notes, favourite. Everything else a saved session has
	(routes, keys, terminal options...) is kept as it is; the app edits it.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError, newId } from './lib/edit';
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
	/** How many replaced passwords a session keeps (the app's default). */
	const HISTORY = 10;

	// svelte-ignore state_referenced_locally
	const raw: Record<string, any> = session ? structuredClone($state.snapshot(session.raw)) : {};
	const auth: Record<string, any> = raw.auth_method ?? { type: 'Password' };
	// svelte-ignore state_referenced_locally
	const credential = raw.credential_id ? vault.credentials.get(raw.credential_id) : undefined;

	// svelte-ignore state_referenced_locally
	let name = $state(duplicate ? `${raw.name ?? ''} (${t('web.edit_copy')})` : (raw.name ?? ''));
	let kind = $state<string>(raw.kind ?? 'ssh');
	let host = $state<string>(raw.host ?? '');
	let port = $state<string>(raw.port ? String(raw.port) : '');
	let username = $state<string>(raw.username ?? '');
	let password = $state('');
	let usePassword = $state(auth.type === 'Password');
	let domain = $state<string>(raw.domain ?? '');
	// svelte-ignore state_referenced_locally
	let folder = $state<string>(session ? (session.folderId ?? '') : (folderId ?? ''));
	let tags = $state<string>(Array.isArray(raw.tags) ? raw.tags.join(', ') : '');
	let notes = $state<string>(raw.notes ?? '');
	let favorite = $state<boolean>(raw.favorite === true);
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

	async function save(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		if (!name.trim()) {
			error = t('web.edit_name_required');
			return;
		}
		const out: Record<string, any> = { ...raw };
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

		if (!raw.credential_id && usePassword) {
			const before = auth.type === 'Password' ? (auth.password as string | undefined) : undefined;
			if (password && password !== before) {
				out.auth_method = { type: 'Password', password };
				// As the app keeps it: the replaced password in front, each once.
				if (before && !fresh) {
					const list = [{ password: before, replaced_at: Math.floor(Date.now() / 1000) }, ...(raw.password_history ?? [])];
					const seen = new Set<string>();
					const kept = list.filter((x: { password: string }) => x.password !== password && !seen.has(x.password) && seen.add(x.password)).slice(0, HISTORY);
					if (kept.length) out.password_history = kept;
					else delete out.password_history;
				}
			} else if (auth.type !== 'Password') {
				// A key login switched to a password left empty: asked on connect.
				out.auth_method = { type: 'Password' };
			}
			// Otherwise the saved login stays as it is (also a password kept
			// elsewhere, password_ref).
		} else if (!out.auth_method) {
			out.auth_method = { type: 'Password' };
		}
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
		{#if credential || raw.credential_id}
			<p class="wide muted">{t('web.edit_credential_kept', { name: credential?.name ?? '' })}</p>
		{:else if usePassword}
			<label class="wide">
				<span>{t('web.edit_password')}</span>
				<input type="password" bind:value={password} autocomplete="new-password" placeholder={hasPassword ? t('web.edit_password_keep') : ''} />
			</label>
		{:else}
			<p class="wide muted">
				{t('web.edit_key_kept')}
				<button type="button" class="link" onclick={() => (usePassword = true)}>{t('web.edit_use_password')}</button>
			</p>
		{/if}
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
	@media (max-width: 560px) {
		.grid {
			grid-template-columns: 1fr;
		}
	}
</style>
