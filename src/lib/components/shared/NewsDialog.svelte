<script lang="ts">
	import { openUrl } from '@tauri-apps/plugin-opener';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import ReleaseNotes from '#lib/components/shared/ReleaseNotes.svelte';
	import { closeNews, newsState, newsText, suspendNews } from '#lib/state/news.svelte.js';
	import { vaultState } from '#lib/state/vault.svelte.js';
	import { getLocale, t } from '#lib/state/i18n.svelte.js';

	/** The project's news: at start with what this device has not shown yet
	 *  (#lib/state/news), or every current item from Settings > About. Messages
	 *  from the Sync account's organizations come first, with their sender. */

	// Locked while it was up: the lock screen gets the keyboard, and the news
	// comes back after unlock.
	$effect(() => {
		if (newsState.open && (vaultState.locked || vaultState.held)) suspendNews();
	});

	let onlyMessages = $derived(newsState.items.length > 0 && newsState.items.every((item) => item.message));

	function posted(date: string): string {
		const [y, m, d] = date.split('-').map(Number);
		try {
			return new Date(y, m - 1, d).toLocaleDateString(getLocale(), { year: 'numeric', month: 'long', day: 'numeric' });
		} catch {
			return date;
		}
	}
</script>

<Modal open={newsState.open} onclose={closeNews} title={onlyMessages ? t('news.messages_title') : t('news.title')} maxWidth="540px" zIndex={150}>
	<div class="news">
		{#each newsState.items as item (item.id)}
			<article class="item">
				<header>
					<h3>{newsText(item).title}</h3>
					<time datetime={item.date}>{posted(item.date)}</time>
				</header>
				{#if item.message}
					<p class="from">
						{t('news.from', { organization: item.message.organizationName })}{#if item.message.persistent}{' · '}{t('news.every_start')}{/if}
					</p>
				{/if}
				{#if newsText(item).body.trim()}
					<ReleaseNotes notes={newsText(item).body} />
				{/if}
				{#if item.link}
					<button class="link" title={item.link} onclick={() => void openUrl(item.link!)}>
						{item.linkLabel?.trim() || t('news.read_more')}
					</button>
				{/if}
			</article>
		{/each}
	</div>

	{#snippet actions()}
		<Button variant="primary" onclick={closeNews}>{t('news.close')}</Button>
	{/snippet}
</Modal>

<style>
	.news {
		display: flex;
		flex-direction: column;
		gap: 12px;
		max-height: min(60vh, 460px);
		overflow-y: auto;
	}

	.item {
		padding: 12px 14px;
		border-radius: 8px;
		background: var(--color-surface-hover);
		border: 1px solid var(--color-border);
	}

	header {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 12px;
		margin-bottom: 8px;
	}

	h3 {
		margin: 0;
		font-size: 0.875rem;
		font-weight: 600;
		color: var(--color-text-primary);
		overflow-wrap: anywhere;
	}

	time {
		flex-shrink: 0;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
	}

	.from {
		margin: -4px 0 8px;
		font-size: 0.75rem;
		color: var(--color-text-secondary);
		overflow-wrap: anywhere;
	}

	.link {
		margin-top: 10px;
		padding: 0;
		border: none;
		background: none;
		font: inherit;
		font-size: 0.75rem;
		color: var(--color-accent);
		text-decoration: underline;
		text-underline-offset: 2px;
		cursor: pointer;
	}
</style>
