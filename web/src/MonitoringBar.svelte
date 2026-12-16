<script lang="ts">
	import { onMount } from 'svelte';
	import Clock from '#lib/components/layout/Clock.svelte';
	import { t } from '../../src/lib/i18n';
	import type { WebSsh } from './lib/ssh';
	import { monitor, type Reading } from './lib/monitoring';

	interface Props {
		ssh: WebSsh | null;
		enabled: boolean;
		routerOS: boolean;
		title: string;
		username: string;
		closed: boolean;
	}

	let { ssh, enabled, routerOS, title, username, closed }: Props = $props();
	let bar: HTMLElement;
	let visible = $state(false);
	let hidden = $state(document.hidden);
	let sample = $state.raw<Reading | 'retrying'>();
	const reading = $derived(sample === 'retrying' ? undefined : sample);
	let unavailable = $state(false);

	onMount(() => {
		// A visible split can be unfocused. Hidden tabs have no intersection.
		const observer = new IntersectionObserver(([entry]) => (visible = entry.isIntersecting));
		observer.observe(bar);
		return () => observer.disconnect();
	});

	$effect(() => {
		if (!enabled) unavailable = false;
		if (!enabled || !ssh || !visible || hidden || unavailable || closed) {
			sample = undefined;
			return;
		}
		return monitor(ssh, routerOS, value => {
			sample = value ?? undefined;
			unavailable = value === null;
		});
	});

	function speed(bytes?: number) {
		if (bytes === undefined) return '—';
		if (bytes < 1024) return bytes + ' B/s';
		if (bytes < 1024 ** 2) return (bytes / 1024).toFixed(1) + ' KB/s';
		if (bytes < 1024 ** 3) return (bytes / 1024 ** 2).toFixed(1) + ' MB/s';
		return (bytes / 1024 ** 3).toFixed(2) + ' GB/s';
	}

	const users = $derived(reading?.users);
	const userList = $derived(users?.map(user => user.startsWith(username + '@') ? user + ' ' + t('monitoring.you') : user).join('\n'));
	const link = $derived(closed ? t('tabs.disconnected') : ssh ? t('statusbar.connected_to', { title }) : t('common.loading'));
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />

{#snippet gauge(label: string, value?: number)}
	{@const color = value === undefined ? 'var(--text-2)' : value >= 85 ? 'var(--danger)' : value >= 60 ? 'var(--color-warning)' : 'var(--success)'}
	<span class="gauge">
		{label}
		<span class="track"><span style:width={value === undefined ? '0' : value + '%'} style:background={color}></span></span>
		<span style:color>{value === undefined ? '—' : value + '%'}</span>
	</span>
{/snippet}

<footer class="monitoring-bar" bind:this={bar} aria-label={t('settings.server_monitoring')}>
	<span class="dot" class:closed class:connected={ssh && !closed} role="img" aria-label={link} title={link}></span>
	{#if closed}
		<span>{link}</span>
	{:else if !enabled}
		<span>{t('monitoring.off')}</span>
	{:else if unavailable}
		<span>{t('monitoring.unavailable')}</span>
	{:else if sample === 'retrying'}
		<span role="status">{t('monitoring.retrying')}</span>
	{:else if reading}
		{@render gauge(t('monitoring.cpu'), reading.cpu)}
		{@render gauge(t('monitoring.ram'), reading.ram)}
		{@render gauge(t('monitoring.disk'), reading.disk)}
		<span><span class="down">↓</span> {speed(reading.down)}</span>
		<span><span class="up">↑</span> {speed(reading.up)}</span>
		{#if reading.uptime}<span>{t('monitoring.uptime_short')} {reading.uptime}</span>{/if}
		<span title={userList}>
			{#if users === undefined}{t('monitoring.users')} —
			{:else if !users.length}{t('monitoring.no_users')}
			{:else if users.length === 1}{t('monitoring.one_user')}
			{:else}{t('monitoring.n_users', { count: users.length })}{/if}
		</span>
	{:else}
		<span>{t('common.loading')}</span>
	{/if}
	<span class="clock"><Clock /></span>
</footer>

<style>
	.monitoring-bar {
		flex: none;
		display: flex;
		align-items: center;
		gap: 16px;
		height: 32px;
		padding: 0 12px;
		background: var(--bg-2);
		border-top: 1px solid var(--border);
		font-size: 11px;
		color: var(--text-2);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
		overflow-x: auto;
		scrollbar-width: thin;
		container-type: inline-size;
	}
	.dot { flex: 0 0 7px; height: 7px; border-radius: 50%; background: currentColor; }
	.connected, .down { color: var(--success); }
	.closed { color: var(--danger); }
	.up { color: var(--accent); }
	.gauge { display: flex; gap: 6px; align-items: center; }
	.track { width: 48px; height: 6px; border-radius: 6px; background: var(--bg); overflow: hidden; }
	.track span { display: block; height: 100%; border-radius: inherit; }
	.clock { margin-left: auto; }
	@container (max-width: 760px) {
		.track, .clock { display: none; }
	}
</style>
