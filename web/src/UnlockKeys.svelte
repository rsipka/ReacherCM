<!--
	"Unlock credential keys at start": right after the vault opens, one
	question per passphrase-protected key that saved credentials use, as in
	the app. A right passphrase is kept in this page's memory until it locks;
	Skip (or three wrong tries) leaves the key to ask at connect.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';
	import { keepPassphrase, opens, type LockedKey } from './lib/unlocked-keys';

	interface Props {
		keys: LockedKey[];
		/** All asked: how many were opened. */
		ondone: (unlocked: number) => void;
	}
	let { keys, ondone }: Props = $props();

	let index = $state(0);
	let tries = $state(0);
	let passphrase = $state('');
	let unlocked = $state(0);
	const current = $derived(keys[index]);

	function next() {
		passphrase = '';
		tries = 0;
		if (index + 1 >= keys.length) ondone(unlocked);
		else index++;
	}

	function submit(event: SubmitEvent) {
		event.preventDefault();
		if (!current || !passphrase) return;
		if (opens(current.key, passphrase)) {
			keepPassphrase(current.key, passphrase);
			unlocked++;
			next();
			return;
		}
		tries++;
		passphrase = '';
		// Three wrong tries: as Skip (the app does the same).
		if (tries >= 3) next();
	}
</script>

{#if current}
	<form class="editor card" onsubmit={submit}>
		<h2>{t('authprompt.title_unlock')}</h2>
		{#if keys.length > 1}<p class="muted">{index + 1} / {keys.length}</p>{/if}
		<p>{t('authprompt.unlock_detail', { key: current.label, credentials: current.usedBy.join(', ') })}</p>
		<label>
			<span>{current.label}</span>
			<!-- svelte-ignore a11y_autofocus -->
			{#key index}<input type="password" bind:value={passphrase} autocomplete="off" data-1p-ignore autofocus aria-invalid={tries > 0} />{/key}
		</label>
		{#if tries > 0}<p class="error" role="alert">{t('authprompt.unlock_retry')}</p>{/if}
		<p class="muted small">{t('authprompt.unlock_hint')}</p>
		<div class="row">
			<button class="primary" type="submit" disabled={!passphrase}>{t('web.unlock')}</button>
			<button type="button" onclick={next}>{t('web.cancel')}</button>
		</div>
	</form>
{/if}
