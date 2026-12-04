<script lang="ts">
	/**
	 * The markers of an item's tags that have a look, in the catalogue's
	 * order; tags without one show nothing. At most MAX_MARKERS, then +N.
	 */
	import TagMarker from './TagMarker.svelte';
	import { tagMarkers } from '#lib/state/tags.svelte.js';
	import { MAX_MARKERS } from '#lib/sessions/tags.js';

	interface Props {
		tags: readonly string[] | undefined | null;
		vaultId?: string | null;
		size?: number;
	}

	let { tags, vaultId = null, size = 9 }: Props = $props();
	let markers = $derived(tagMarkers(tags, vaultId));
	let shown = $derived(markers.slice(0, MAX_MARKERS));
</script>

{#if markers.length}
	<span class="tag-markers" title={markers.map((m) => m.tag).join(', ')}>
		{#each shown as m (m.tag)}
			<TagMarker shape={m.shape} color={m.color} {size} title={m.tag} />
		{/each}
		{#if markers.length > shown.length}
			<span class="more">+{markers.length - shown.length}</span>
		{/if}
	</span>
{/if}

<style>
	.tag-markers {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		flex-shrink: 0;
	}

	.more {
		font-size: var(--text-2xs);
		line-height: 1;
		color: var(--color-text-tertiary);
	}
</style>
