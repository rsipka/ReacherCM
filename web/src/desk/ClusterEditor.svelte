<script lang="ts">
	// The Kubernetes page's cluster editor, in the web app: clusters are
	// added and edited in the app (their kubeconfig is saved in the vault
	// there); the web app opens the saved ones.
	import { t } from '../../../src/lib/i18n';

	interface Props {
		oncancel?: () => void;
		onclose?: () => void;
		[key: string]: unknown;
	}
	let { oncancel, onclose }: Props = $props();
	const close = () => (oncancel ?? onclose)?.();
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={(e) => e.target === e.currentTarget && close()}>
	<div class="card" role="dialog" aria-modal="true">
		<p>{t('web.k8s_edit_in_app')}</p>
		<button onclick={close}>{t('web.close')}</button>
	</div>
</div>

<style>
	.overlay {
		position: fixed;
		inset: 0;
		display: flex;
		align-items: center;
		justify-content: center;
		background: rgb(0 0 0 / 40%);
		z-index: 50;
	}
	.card {
		max-width: 420px;
	}
</style>
