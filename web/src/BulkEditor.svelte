<!--
	Several sessions edited at once, as in the app's bulk editor: each field
	starts at "Keep" and only the ones changed are saved; a field a session
	does not take is left alone on it. A credential can be picked only when
	all of them are in one vault. Review shows what changes before Save.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError } from './lib/edit';
	import { appliesTo, applyPatch, changedFields, OWN, parseTags, PERSONAL, type BulkField, type BulkPatch } from './lib/bulk';
	import TabColors from './TabColors.svelte';
	import type { Picked } from './lib/tree';

	interface Props {
		picked: Picked[];
		onsave: (patch: BulkPatch) => Promise<void>;
		oncancel: () => void;
	}
	let { picked, onsave, oncancel }: Props = $props();

	const total = $derived(picked.length);
	const vaultIds = $derived(new Set(picked.map((p) => p.vault.id)));
	/** One vault: its credentials can be picked. */
	const oneVault = $derived(vaultIds.size === 1 ? picked[0].vault : null);
	const allShared = $derived(picked.every((p) => !p.vault.personal));

	type Mode = 'keep' | 'set' | 'clear';
	let credential = $state<string>('@keep');
	let username = $state<{ mode: Mode; value: string }>({ mode: 'keep', value: '' });
	let password = $state<{ mode: Mode; value: string }>({ mode: 'keep', value: '' });
	let port = $state<{ mode: Mode; value: string }>({ mode: 'keep', value: '' });
	let domain = $state<{ mode: Mode; value: string }>({ mode: 'keep', value: '' });
	let tagsAdd = $state('');
	let tagsRemove = $state('');
	let notes = $state<{ mode: 'keep' | 'replace' | 'append' | 'clear'; value: string }>({ mode: 'keep', value: '' });
	let favorite = $state<'keep' | 'on' | 'off'>('keep');
	let tabMode = $state<'keep' | 'set'>('keep');
	let tabColor = $state<string | null>(null);
	let reviewing = $state(false);
	let busy = $state(false);
	let error = $state('');

	const patch = $derived.by<BulkPatch>(() => {
		const p: BulkPatch = {};
		if (credential !== '@keep') p.credential = credential === '@folder' ? null : credential;
		if (username.mode === 'set') p.username = username.value;
		if (password.mode === 'set' && password.value) p.password = password.value;
		if (password.mode === 'clear') p.password = null;
		const n = Number(port.value);
		if (port.mode === 'set' && Number.isInteger(n) && n > 0 && n < 65536) p.port = n;
		if (domain.mode === 'set') p.domain = domain.value;
		if (domain.mode === 'clear') p.domain = null;
		const add = parseTags(tagsAdd);
		const remove = parseTags(tagsRemove);
		if (add.length) p.tagsAdd = add;
		if (remove.length) p.tagsRemove = remove;
		if (notes.mode === 'clear') p.notes = { mode: 'clear' };
		else if (notes.mode !== 'keep' && notes.value) p.notes = { mode: notes.mode, text: notes.value };
		if (favorite !== 'keep') p.favorite = favorite === 'on';
		if (tabMode === 'set') p.tabColor = tabColor;
		return p;
	});
	const fields = $derived(changedFields(patch));
	/** The credential choice that decides whose login it is. */
	const chosen = $derived(patch.credential);

	function applying(field: BulkField): number {
		return picked.filter((p) => appliesTo(field, p.session.raw, p.vault.folders, chosen)).length;
	}

	/** The values a field has now: the one, or "Mixed". */
	function current(get: (raw: Record<string, any>) => unknown): string {
		const values = new Set(picked.map((p) => String(get(p.session.raw) ?? '')));
		if (values.size !== 1) return t('bulk.mixed');
		const [v] = values;
		// "Keep (none)", not "Keep ((none))".
		return v || t('bulk.none').replace(/^\((.*)\)$/, '$1');
	}

	/** Sessions that change, once the patch is made. */
	const changing = $derived(
		picked.filter((p) => applyPatch(p.session.raw, patch, p.vault.folders, !p.vault.personal).changed)
	);

	const LABELS: Record<BulkField, string> = {
		credential: 'credential.login',
		username: 'web.edit_username',
		password: 'web.edit_password',
		port: 'web.edit_port',
		domain: 'bulk.domain',
		tags: 'bulk.tags',
		notes: 'web.edit_notes',
		favorite: 'web.edit_favorite',
		tab_color: 'tabcolor.label'
	};

	async function save() {
		error = '';
		busy = true;
		try {
			await onsave($state.snapshot(patch) as BulkPatch);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

{#snippet modes(value: { mode: Mode; value: string }, clear: boolean, field: BulkField, now: string)}
	<select bind:value={value.mode} aria-label={t(LABELS[field])}>
		<option value="keep">{t('bulk.keep_value', { value: now })}</option>
		<option value="set">{t('web.bulk_set')}</option>
		{#if clear}<option value="clear">{t('bulk.clear')}</option>{/if}
	</select>
{/snippet}

<div class="editor card">
	<h2>{t('bulk.title', { count: String(total) })}</h2>
	<p class="muted">{t('bulk.intro_keep')}</p>
	{#if !reviewing}
		<div class="fields">
			<div class="field">
				<span class="label">{t('credential.login')}</span>
				<select bind:value={credential}>
					<option value="@keep">{t('bulk.keep_value', { value: current((r) => r.credential_id) })}</option>
					<option value="@folder">{t('bulk.folder_credential')}</option>
					<option value={OWN}>{t('credential.own_login')}</option>
					{#if allShared}<option value={PERSONAL}>{t('credential.personal_login')}</option>{/if}
					{#each oneVault ? [...oneVault.credentials.values()].filter((c) => typeof c.id === 'string') : [] as c (c.id)}
						<option value={c.id}>{c.name}{c.username ? ` (${c.username})` : ''}</option>
					{/each}
				</select>
				{#if !oneVault}<small class="hint">{t('bulk.one_vault_only')}</small>{/if}
				{#if credential !== '@keep'}<small class="hint">{t('bulk.applies', { count: String(applying('credential')), total: String(total) })}</small>{/if}
			</div>
			<div class="field">
				<span class="label">{t('web.edit_username')}</span>
				{@render modes(username, false, 'username', current((r) => r.username))}
				{#if username.mode === 'set'}
					<input bind:value={username.value} autocomplete="off" data-1p-ignore spellcheck="false" />
					<small class="hint">{t('bulk.applies', { count: String(applying('username')), total: String(total) })}</small>
				{/if}
			</div>
			<div class="field">
				<span class="label">{t('web.edit_password')}</span>
				{@render modes(password, true, 'password', '•••')}
				{#if password.mode === 'set'}
					<input type="password" bind:value={password.value} autocomplete="off" data-1p-ignore />
				{/if}
				{#if password.mode !== 'keep'}
					<small class="hint">{password.mode === 'clear' ? t('bulk.will_clear') : t('bulk.password_set_on', { count: String(applying('password')), total: String(total) })}</small>
				{/if}
			</div>
			<div class="field">
				<span class="label">{t('web.edit_port')}</span>
				{@render modes(port, false, 'port', current((r) => r.port))}
				{#if port.mode === 'set'}
					<input bind:value={port.value} inputmode="numeric" />
				{/if}
			</div>
			<div class="field">
				<span class="label">{t('bulk.domain')}</span>
				{@render modes(domain, true, 'domain', current((r) => (r.kind === 'rdp' ? r.domain : '')))}
				{#if domain.mode === 'set'}<input bind:value={domain.value} autocomplete="off" spellcheck="false" />{/if}
				{#if domain.mode !== 'keep'}<small class="hint">{t('bulk.applies', { count: String(applying('domain')), total: String(total) })}</small>{/if}
			</div>
			<div class="field">
				<span class="label">{t('bulk.tags_add')}</span>
				<input bind:value={tagsAdd} placeholder={t('web.edit_tags_hint')} />
			</div>
			<div class="field">
				<span class="label">{t('bulk.tags_remove')}</span>
				<input bind:value={tagsRemove} placeholder={t('web.edit_tags_hint')} />
			</div>
			<div class="field wide">
				<span class="label">{t('web.edit_notes')}</span>
				<select bind:value={notes.mode}>
					<option value="keep">{t('bulk.keep_value', { value: t('bulk.notes_on', { count: String(picked.filter((p) => p.session.raw.notes).length), total: String(total) }) })}</option>
					<option value="replace">{t('bulk.notes_replace')}</option>
					<option value="append">{t('bulk.notes_append')}</option>
					<option value="clear">{t('bulk.clear')}</option>
				</select>
				{#if notes.mode === 'replace' || notes.mode === 'append'}<textarea rows="3" bind:value={notes.value}></textarea>{/if}
			</div>
			<div class="field">
				<span class="label">{t('web.edit_favorite')}</span>
				<select bind:value={favorite}>
					<option value="keep">{t('bulk.keep_value', { value: current((r) => (r.favorite ? t('bulk.favorite_on') : t('bulk.favorite_off'))) })}</option>
					<option value="on">{t('bulk.favorite_on')}</option>
					<option value="off">{t('bulk.favorite_off')}</option>
				</select>
			</div>
			<div class="field">
				<span class="label">{t('tabcolor.label')}</span>
				<select bind:value={tabMode}>
					<option value="keep">{t('bulk.keep_value', { value: current((r) => r.tab_color) })}</option>
					<option value="set">{t('web.bulk_set')}</option>
				</select>
			</div>
			{#if tabMode === 'set'}
				<div class="field wide"><TabColors bind:value={tabColor} /></div>
			{/if}
		</div>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
		<div class="row">
			<button class="primary" disabled={!fields.length} onclick={() => (reviewing = true)}>{t('bulk.review')}</button>
			<button onclick={oncancel}>{t('web.cancel')}</button>
		</div>
	{:else}
		<p>{t('bulk.confirm_intro', { fields: String(fields.length), count: String(changing.length) })}</p>
		<ul class="review">
			{#each fields as f (f)}
				{@const n = f === 'tags' || f === 'notes' || f === 'favorite' || f === 'tab_color' ? total : applying(f)}
				<li>
					<strong>{t(LABELS[f])}</strong>
					{#if n < total}<span class="muted"> · {t('bulk.skipped_n', { count: String(total - n) })}</span>{/if}
				</li>
			{/each}
		</ul>
		<details>
			<summary>{t('bulk.sessions_list', { count: String(changing.length) })}</summary>
			<ul class="names">
				{#each changing as p (p.vault.id + p.session.id)}<li>{p.session.name}</li>{/each}
			</ul>
		</details>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
		<div class="row">
			<button class="primary" disabled={busy || !changing.length} onclick={save}>{busy ? t('web.edit_saving') : t('bulk.apply_n', { count: String(changing.length) })}</button>
			<button onclick={() => (reviewing = false)} disabled={busy}>{t('web.back')}</button>
		</div>
	{/if}
</div>

<style>
	.editor {
		align-items: stretch;
	}
	h2,
	p {
		margin: 0;
	}
	.fields {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 10px 12px;
	}
	@media (max-width: 560px) {
		.fields {
			grid-template-columns: 1fr;
		}
	}
	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}
	.wide {
		grid-column: 1 / -1;
	}
	.label {
		font-size: 12px;
		color: var(--text-2);
	}
	input,
	select,
	textarea {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
	}
	.hint {
		font-size: 11px;
		color: var(--text-2);
	}
	.muted {
		color: var(--text-2);
	}
	.review,
	.names {
		margin: 0;
		padding-left: 18px;
		font-size: 13px;
	}
	.names {
		max-height: 160px;
		overflow-y: auto;
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
