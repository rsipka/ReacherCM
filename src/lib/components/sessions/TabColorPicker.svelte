<!--
	A session's or folder's tab colour: as the folder above says (showing
	what that gives), none, or one of the named colours. Saves on each pick.
-->
<script lang="ts">
	import { folderColors } from '#lib/data/palette.js';
	import { NO_TAB_COLOR } from '#lib/sessions/tab-colors.js';
	import { t } from '#lib/state/i18n.svelte.js';

	interface Props {
		/** A colour name, `none`, or null to follow the folder above. */
		value: string | null;
		/** The CSS colour that following the folder gives, if any. */
		inherited?: string | null;
		/** Label of the "follow" choice; a session follows its folder, a folder the one above. */
		inheritLabel?: string;
		/** Leave out "follow" (bulk edit offers it as a separate choice). */
		noInherit?: boolean;
		onchange: (value: string | null) => void;
	}

	let { value, inherited = null, inheritLabel, noInherit = false, onchange }: Props = $props();
	let followLabel = $derived(inheritLabel ?? t('tabcolor.inherit'));
</script>

<div class="colors" role="radiogroup" aria-label={t('tabcolor.label')}>
	{#if !noInherit}
		<button
			type="button"
			class="swatch inherit"
			class:current={!value}
			role="radio"
			aria-checked={!value}
			title={followLabel}
			aria-label={followLabel}
			style:--inherited={inherited ?? 'transparent'}
			onclick={() => onchange(null)}
		>
			<svg width="12" height="12" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 19V5M5 12l7-7 7 7" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" /></svg>
		</button>
	{/if}
	<button type="button" class="swatch none" class:current={value === NO_TAB_COLOR} role="radio" aria-checked={value === NO_TAB_COLOR} title={t('tabcolor.none')} aria-label={t('tabcolor.none')} onclick={() => onchange(NO_TAB_COLOR)}>
		<svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 10L10 2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /></svg>
	</button>
	{#each folderColors as c (c.key)}
		<button type="button" class="swatch" class:current={value === c.key} role="radio" aria-checked={value === c.key} title={c.key} aria-label={c.key} style:background={c.hex} onclick={() => onchange(c.key)}></button>
	{/each}
</div>

<style>
	.colors {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.swatch {
		width: 22px;
		height: 22px;
		border-radius: 50%;
		border: 2px solid transparent;
		padding: 0;
		cursor: pointer;
		box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.15);
		flex-shrink: 0;
	}

	.swatch.none,
	.swatch.inherit {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		background: var(--color-bg-secondary);
		color: var(--color-text-secondary);
	}

	/* "As the folder says": the colour that gives, as a ring. */
	.swatch.inherit {
		box-shadow: inset 0 0 0 3px var(--inherited), inset 0 0 0 4px rgba(0, 0, 0, 0.15);
	}

	.swatch.current {
		border-color: var(--color-text-primary);
	}

	.swatch:focus-visible {
		outline: 2px solid var(--color-accent);
		outline-offset: 1px;
	}
</style>
