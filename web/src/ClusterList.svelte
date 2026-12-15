<!--
	The Kubernetes tab beside Sessions: the clusters saved in the app's
	DevOps page (the personal vault). A click opens one in a tab, through
	its route. Adding or changing a cluster stays in the app.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import type { K8sCluster } from './lib/https';

	interface Props {
		clusters: K8sCluster[];
		search: string;
		open: Set<string>;
		current: string | null;
		onopen: (cluster: K8sCluster) => void;
	}
	let { clusters, search = $bindable(), open, current, onopen }: Props = $props();

	const query = $derived(search.trim().toLowerCase());
	const shown = $derived(
		clusters.filter((c) => !query || [c.name, c.context, c.server, ...c.tags].some((v) => v.toLowerCase().includes(query)))
	);
</script>

<div class="clusters">
	<input class="search" type="search" placeholder={t('k8s.search')} bind:value={search} />
	<div class="list">
		{#each shown as c (c.id)}
			<button class="row" class:open={open.has(c.id)} class:current={current === c.id} onclick={() => onopen(c)}>
				<span class="name">
					{c.name}
					{#if c.environment !== 'none'}
						<span class="env" class:prod={c.environment === 'production'}>{t(`env.${c.environment}`)}</span>
					{/if}
				</span>
				<span class="muted">{c.context}{c.server ? ` · ${c.server}` : ''}</span>
			</button>
		{:else}
			<p class="muted">{t('web.k8s_none')}</p>
		{/each}
	</div>
</div>

<style>
	.clusters {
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
	.row {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		width: 100%;
		text-align: left;
		background: none;
		border: 0;
		border-radius: 6px;
		padding: 6px 8px;
		gap: 2px;
	}
	.row:hover,
	.row.current {
		background: var(--hover, rgba(127, 127, 127, 0.12));
	}
	.row.open .name {
		font-weight: 600;
	}
	.name {
		display: flex;
		gap: 6px;
		align-items: center;
	}
	.muted {
		color: var(--muted);
		font-size: 12px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		max-width: 100%;
	}
	.env {
		font-size: 10px;
		padding: 0 5px;
		border-radius: 4px;
		border: 1px solid var(--border);
	}
	.env.prod {
		color: #fff;
		background: #c62828;
		border-color: #c62828;
	}
</style>
