<!--
	The app's tab colour swatches: follow the folder (↑, tinted with the
	colour that comes from above), no colour, or one of the palette's.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { folderColors } from '#lib/data/palette.js';
	import { NO_TAB_COLOR } from '#lib/sessions/tab-colors.js';

	interface Props {
		/** A colour name, 'none', or null to follow the folder. */
		value: string | null;
		/** The colour that comes from above, as CSS. */
		inherited?: string | null;
		/** What following means here. */
		inheritLabel?: string;
		label?: string;
	}
	let { value = $bindable(), inherited = null, inheritLabel, label }: Props = $props();
	const follow = $derived(inheritLabel ?? t('tabcolor.inherit'));
</script>

<div class="colors-field">
	<span class="label">{label ?? t('tabcolor.label')}</span>
	<div class="colors" role="radiogroup" aria-label={label ?? t('tabcolor.label')}>
		<button type="button" class="swatch inherit" class:current={!value} role="radio" aria-checked={!value} title={follow} aria-label={follow} style:--inherited={inherited ?? 'transparent'} onclick={() => (value = null)}>↑</button>
		<button type="button" class="swatch none" class:current={value === NO_TAB_COLOR} role="radio" aria-checked={value === NO_TAB_COLOR} title={t('tabcolor.none')} aria-label={t('tabcolor.none')} onclick={() => (value = NO_TAB_COLOR)}>⁄</button>
		{#each folderColors as c (c.key)}
			<button type="button" class="swatch" class:current={value === c.key} role="radio" aria-checked={value === c.key} title={c.key} aria-label={c.key} style:background={c.hex} onclick={() => (value = c.key)}></button>
		{/each}
	</div>
</div>

<style>
	.colors-field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.label {
		font-size: 12px;
		color: var(--text-2);
	}
	.colors {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.swatch {
		width: 22px;
		height: 22px;
		padding: 0;
		border-radius: 50%;
		border: 1px solid var(--border);
		font-size: 11px;
		line-height: 1;
		display: grid;
		place-items: center;
		color: var(--text-2);
		background: transparent;
	}
	.swatch.inherit {
		box-shadow: inset 0 -6px 0 var(--inherited);
	}
	.swatch.current {
		outline: 2px solid var(--accent, #4c8bf5);
		outline-offset: 1px;
	}
</style>
