<!--
	A terminal theme picker: the app themes' colours and the bundled iTerm2
	schemes, as the app lists them. The person's own themes are kept in the
	app's settings vault, which the browser does not read: one already
	chosen stays chosen and shows as such.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { appThemeName, loadTermThemes, termThemes } from './lib/term-theme.svelte';
	import { prefs } from './lib/prefs.svelte';

	interface Props {
		value: string;
		/** The label of "no theme of its own" (default: the app theme's colours). */
		defaultLabel?: string;
	}
	let { value = $bindable(), defaultLabel }: Props = $props();

	void loadTermThemes();

	const list = $derived(termThemes());
	const app = $derived(list.filter((x) => x.kind === 'app'));
	const schemes = $derived(list.filter((x) => x.kind === 'scheme'));
	const known = $derived(!value || list.some((x) => x.id === value));
	const shade = (light: boolean) => (light ? t('termtheme.light') : t('termtheme.dark'));
</script>

<select bind:value>
	<option value="">{defaultLabel ?? t('termtheme.follow_app', { name: appThemeName(prefs) })}</option>
	{#if !known}
		<option {value}>{value.startsWith('custom:') ? t('web.termtheme_custom') : value}</option>
	{/if}
	{#if app.length}
		<optgroup label={t('termtheme.group_app')}>
			{#each app as theme (theme.id)}<option value={theme.id}>{theme.name} ({shade(theme.light)})</option>{/each}
		</optgroup>
		<optgroup label={t('termtheme.group_schemes')}>
			{#each schemes as theme (theme.id)}<option value={theme.id}>{theme.name} ({shade(theme.light)})</option>{/each}
		</optgroup>
	{/if}
</select>
