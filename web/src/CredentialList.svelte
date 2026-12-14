<!--
	The Credentials tab beside Sessions, as on the desktop: every opened
	vault's saved credentials, by vault. A click edits one (in its vault's
	page); "+" on a vault adds one there.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { vaultLabel } from './lib/tree';
	import type { VaultView } from './lib/vault';

	interface Props {
		vaults: VaultView[];
		search: string;
		/** Edit a credential (its id), or add one (null), in a vault. */
		onopen: (vault: VaultView, credentialId: string | null) => void;
	}
	let { vaults, search = $bindable(), onopen }: Props = $props();

	const query = $derived(search.trim().toLowerCase());

	function writable(vault: VaultView): boolean {
		return !!vault.source && !vault.readOnly && !vault.error;
	}

	const shown = $derived(
		vaults
			.filter((v) => !v.error)
			.map((vault) => ({
				vault,
				list: [...vault.credentials.values()]
					.filter((c) => typeof c.id === 'string')
					.filter((c) => !query || [c.name, c.username, c.domain].some((v) => typeof v === 'string' && v.toLowerCase().includes(query)))
					.sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { numeric: true }))
			}))
			.filter(({ vault, list }) => list.length > 0 || (!query && writable(vault)))
	);
</script>

<div class="creds">
	<input class="search" type="search" placeholder={t('web.search')} aria-label={t('web.search')} bind:value={search} />
	<div class="list">
		{#if shown.length === 0}
			<p class="muted">{query ? t('web.cred_search_none') : t('web.cred_none')}</p>
		{/if}
		{#each shown as { vault, list } (vault.id)}
			<div class="vault-row">
				<span class="vault">{vaultLabel(vault)}{#if vault.organization}<span class="org">{vault.organization}</span>{/if}</span>
				{#if writable(vault)}
					<button class="add" title={t('web.cred_new')} aria-label={t('web.cred_new')} onclick={() => onopen(vault, null)}>+</button>
				{/if}
			</div>
			{#if list.length === 0}
				<p class="muted none">{t('web.cred_none')}</p>
			{/if}
			{#each list as c (c.id)}
				<button class="row" onclick={() => onopen(vault, c.id)}>
					<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
						{#if c.auth_method?.type === 'Key'}
							<circle cx="7.5" cy="15.5" r="4.5" /><path d="M10.7 12.3 21 2M16 7l3 3M18 5l2 2" />
						{:else}
							<circle cx="12" cy="8" r="4" /><path d="M4 21c0-4.4 3.6-8 8-8s8 3.6 8 8" />
						{/if}
					</svg>
					<span class="text">
						<span class="name">{c.name}</span>
						<span class="sub">{c.domain ? `${c.domain}\\` : ''}{c.username} · {c.auth_method?.type === 'Key' ? t('web.cred_uses_key') : t('web.cred_uses_password')}</span>
					</span>
				</button>
			{/each}
		{/each}
	</div>
</div>

<style>
	.creds {
		display: flex;
		flex-direction: column;
		min-height: 0;
		flex: 1;
	}
	.search {
		margin-bottom: 8px;
	}
	.list {
		overflow-y: auto;
		min-height: 0;
		flex: 1;
	}
	.vault-row {
		display: flex;
		align-items: center;
		gap: 6px;
		margin-top: 10px;
		padding: 2px 4px;
	}
	.vault {
		flex: 1;
		font-weight: 600;
		font-size: 13px;
		display: flex;
		gap: 6px;
		align-items: center;
	}
	.org {
		font-weight: normal;
		font-size: 11px;
		color: var(--muted);
	}
	.add {
		padding: 0 8px;
		line-height: 20px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		text-align: left;
		background: none;
		border: none;
		border-radius: 6px;
		padding: 5px 8px;
		color: inherit;
		cursor: pointer;
	}
	.row:hover,
	.row:focus-visible {
		background: var(--bg-3, rgba(127, 127, 127, 0.15));
	}
	.text {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.name,
	.sub {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.sub {
		font-size: 12px;
		color: var(--muted);
	}
	.none {
		font-size: 12px;
		margin: 2px 8px;
	}
</style>
