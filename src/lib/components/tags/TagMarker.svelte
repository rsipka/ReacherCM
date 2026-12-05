<script lang="ts">
	/** One tag's marker: a coloured circle, square or hexagon. */
	import { tagColorCss, type TagShape } from '#lib/sessions/tags.js';

	interface Props {
		shape: Exclude<TagShape, 'none'>;
		color?: string | null;
		size?: number;
		title?: string;
	}

	let { shape, color = null, size = 9, title }: Props = $props();
	let fill = $derived(tagColorCss(color) ?? 'var(--color-text-secondary)');
</script>

<svg class="tag-marker" width={size} height={size} viewBox="0 0 10 10" role="img" aria-label={title} style:color={fill}>
	{#if title}<title>{title}</title>{/if}
	{#if shape === 'circle'}
		<circle cx="5" cy="5" r="4.5" fill="currentColor" />
	{:else if shape === 'square'}
		<rect x="0.75" y="0.75" width="8.5" height="8.5" rx="1.5" fill="currentColor" />
	{:else}
		<path d="M5 0.3 9.1 2.65v4.7L5 9.7 0.9 7.35v-4.7z" fill="currentColor" />
	{/if}
</svg>

<style>
	.tag-marker {
		flex-shrink: 0;
		display: block;
	}
</style>
