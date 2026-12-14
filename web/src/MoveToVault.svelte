<!--
	Sessions moved to another vault, as the app's Move to > Another vault…:
	pick the vault and a folder there, and whether the saved credentials they
	use are copied along (else their links go and they keep their own login).
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { EditError } from './lib/edit';
	import { credentialOf } from './lib/bulk';
	import { vaultLabel, type Picked } from './lib/tree';
	import type { VaultView } from './lib/vault';

	interface Props {
		picked: Picked[];
		vaults: VaultView[];
		onsave: (target: VaultView, folderId: string | null, copy: boolean) => Promise<void>;
		oncancel: () => void;
	}
	let { picked, vaults, onsave, oncancel }: Props = $props();

	const from = $derived(new Set(picked.map((p) => p.vault.id)));
	const choices = $derived(vaults.filter((v) => !v.error && v.source && !v.readOnly));
	let target = $state<string>('');
	let folder = $state('');
	let copy = $state(true);
	let busy = $state(false);
	let error = $state('');

	const chosen = $derived(choices.find((v) => v.id === target) ?? null);
	const usesCredentials = $derived(
		picked.some(
			(p) =>
				credentialOf(p.session.raw, p.vault.folders) !== null ||
				(Array.isArray(p.session.raw.jump_chain) && p.session.raw.jump_chain.some((h: any) => typeof h?.credential_id === 'string' && h.credential_id))
		)
	);
	const moving = $derived(picked.filter((p) => p.vault.id !== target).length);

	function pick(id: string) {
		target = id;
		folder = '';
	}

	function paths(vault: VaultView): { id: string; path: string }[] {
		const byId = new Map(vault.folders.map((f) => [f.id, f]));
		return vault.folders
			.map((f) => {
				const names: string[] = [];
				const seen = new Set<string>();
				let c: typeof f | undefined = f;
				while (c && !seen.has(c.id)) {
					seen.add(c.id);
					names.unshift(c.name);
					c = c.parent_id ? byId.get(c.parent_id) : undefined;
				}
				return { id: f.id, path: names.join(' / ') };
			})
			.sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true }));
	}

	async function save() {
		if (!chosen) return;
		error = '';
		busy = true;
		try {
			await onsave(chosen, folder || null, copy);
		} catch (e) {
			error = t(e instanceof EditError ? e.key : 'web.edit_failed');
		} finally {
			busy = false;
		}
	}
</script>

<div class="editor card">
	<h2>{t('session.vault_move_title', { count: String(picked.length) })}</h2>
	<span class="label">{t('session.vault_move_to')}</span>
	<div class="list" role="radiogroup" aria-label={t('session.vault_move_to')}>
		{#each choices as v (v.id)}
			{@const here = from.size === 1 && from.has(v.id)}
			<button type="button" role="radio" aria-checked={target === v.id} class:chosen={target === v.id} disabled={here} onclick={() => pick(v.id)}>
				<span class="name">{vaultLabel(v)}</span>
				{#if here}<span class="meta">{t('session.vault_current')}</span>{:else if v.organization}<span class="meta">{v.organization}</span>{/if}
			</button>
		{/each}
	</div>
	{#if chosen}
		<label>
			<span class="label">{t('session.move_to_folder')}</span>
			<select bind:value={folder}>
				<option value="">{t('session.vault_no_folder')}</option>
				{#each paths(chosen) as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
			</select>
		</label>
		{#if usesCredentials}
			<label class="check">
				<input type="checkbox" bind:checked={copy} />
				<span>{t('session.vault_copy_credentials')}</span>
			</label>
			<p class="hint">{copy ? t('session.vault_copy_credentials_hint') : t('session.vault_unlink_credentials_hint')}</p>
		{/if}
		{#if !chosen.personal}<p class="hint warn">{t('session.vault_shared_warning')}</p>{/if}
		{#if from.size > 1}<p class="hint">{t('session.vault_from_several')}</p>{/if}
	{/if}
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	<div class="row">
		<button class="primary" disabled={!chosen || !moving || busy} onclick={save}>{busy ? t('web.edit_saving') : t('session.move_n', { count: String(moving) })}</button>
		<button onclick={oncancel} disabled={busy}>{t('web.cancel')}</button>
	</div>
</div>

<style>
	.editor {
		align-items: stretch;
	}
	h2,
	p {
		margin: 0;
	}
	.label {
		font-size: 12px;
		color: var(--text-2);
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.list {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.list button {
		display: flex;
		align-items: center;
		gap: 8px;
		text-align: left;
	}
	.list button.chosen {
		outline: 2px solid var(--accent);
	}
	.name {
		flex: 1;
	}
	.meta {
		font-size: 11px;
		color: var(--text-2);
	}
	select {
		width: 100%;
	}
	label.check {
		flex-direction: row;
		align-items: center;
		gap: 8px;
		font-size: 13px;
	}
	.hint {
		font-size: 12px;
		color: var(--text-2);
	}
	.warn {
		color: var(--color-warning, #b7791f);
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
