<script lang="ts">
	import { getStats } from '#lib/state/monitoring.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import McpSessionBar from './McpSessionBar.svelte';
	import ShareBar from '#lib/components/share/ShareBar.svelte';
	import Clock from '#lib/components/layout/Clock.svelte';
	import SyncAccountIndicator from '#lib/components/layout/SyncAccountIndicator.svelte';
	import HistoryIndicator from '#lib/components/layout/HistoryIndicator.svelte';
	import HeldKeysIndicator from '#lib/components/layout/HeldKeysIndicator.svelte';
	import { getActiveTab } from '#lib/state/tabs.svelte.js';

	interface Props {
		connectionId?: string;
		sshUser?: string;
		/** The id this session is shared under, for the MCP controls. */
		sessionId?: string;
		/** Server monitoring is off for this tab (its session or Settings). */
		monitoringOff?: boolean;
	}

	let { connectionId, sshUser, sessionId, monitoringOff = false }: Props = $props();

	let reading = $derived(connectionId && !monitoringOff ? getStats(connectionId) : undefined);
	// Monitoring gave up for this session: no figures, and say so.
	let unavailable = $derived(!!reading?.unavailable);
	let stats = $derived(unavailable ? undefined : reading);

	// This bar is the window's bottom row while it shows (monitor-bar.svelte.ts),
	// so it carries what the status bar said: the connection's state, as the
	// tab's mark shows it, and the time.
	let tab = $derived(getActiveTab());
	let link = $derived(tab?.type === 'ssh' ? tab.link : undefined);
	let linkLabel = $derived(
		link === 'down'
			? t('tabs.disconnected')
			: link === 'reconnecting'
				? t('terminal.reconnecting')
				: tab?.type === 'ssh' && tab.connectionId
					? t('statusbar.connected_to', { title: tab.title })
					: t('statusbar.local')
	);

	let cpuColor = $derived.by(() => {
		if (!stats) return 'var(--color-text-secondary)';
		if (stats.cpu >= 85) return 'var(--color-danger)';
		if (stats.cpu >= 60) return 'var(--color-warning)';
		return 'var(--color-success)';
	});

	let ramPercent = $derived(stats && stats.ramTotal > 0 ? Math.round((stats.ramUsed / stats.ramTotal) * 100) : 0);

	let ramColor = $derived.by(() => {
		if (ramPercent >= 85) return 'var(--color-danger)';
		if (ramPercent >= 60) return 'var(--color-warning)';
		return 'var(--color-success)';
	});

	let diskColor = $derived.by(() => {
		if (!stats) return 'var(--color-text-secondary)';
		if (stats.disk >= 85) return 'var(--color-danger)';
		if (stats.disk >= 60) return 'var(--color-warning)';
		return 'var(--color-success)';
	});

	let usersText = $derived.by(() => {
		if (!stats || stats.users.length === 0) return t('monitoring.no_users');
		if (stats.users.length === 1) return t('monitoring.one_user');
		return t('monitoring.n_users', { count: stats.users.length });
	});

	// Format user entries for the tooltip: "root@pts/0 (you)" or "deploy@pts/1"
	let usersList = $derived.by(() => {
		if (!stats) return [];
		return stats.users.map((entry) => {
			const username = entry.split('@')[0];
			const isYou = sshUser && username === sshUser;
			return { entry, isYou };
		});
	});

	function formatSpeed(bytesPerSec: number): string {
		if (bytesPerSec < 1024) return `${bytesPerSec} B/s`;
		if (bytesPerSec < 1024 * 1024) return `${(bytesPerSec / 1024).toFixed(1)} KB/s`;
		if (bytesPerSec < 1024 * 1024 * 1024) return `${(bytesPerSec / (1024 * 1024)).toFixed(1)} MB/s`;
		return `${(bytesPerSec / (1024 * 1024 * 1024)).toFixed(2)} GB/s`;
	}

	// A MikroTik also says how warm it is, its supply voltage and its uptime.
	let tempColor = $derived.by(() => {
		const c = stats?.temperature;
		if (c == null) return 'var(--color-text-secondary)';
		if (c >= 85) return 'var(--color-danger)';
		if (c >= 70) return 'var(--color-warning)';
		return 'var(--color-text-secondary)';
	});

	let netDown = $derived(stats ? formatSpeed(stats.netDown ?? 0) : '0 B/s');
	let netUp = $derived(stats ? formatSpeed(stats.netUp ?? 0) : '0 B/s');

	let showTooltip = $state(false);
</script>

<!-- Sized by its own width, not the window's: beside an open sidebar, at a
     larger interface size, or in a split, the pane is narrower than the
     window says. -->
<div class="monitoring-wrap">
{#snippet linkState()}
	<span
		class="link"
		class:connected={tab?.type === 'ssh' && !link}
		class:down={link === 'down'}
		class:reconnecting={link === 'reconnecting'}
		role="status"
		title={linkLabel}
		aria-label={linkLabel}
	>
		<span class="link-dot"></span>
		<!-- Said in words only when something is wrong: green needs no caption. -->
		{#if link}<span class="link-text">{linkLabel}</span>{/if}
	</span>
{/snippet}

<!-- Dimmed while the connection is down: the figures are the last ones read. -->
<div class="monitoring-bar" class:stale={link === 'down'} class:disconnected={!stats}>
	<div class="bar-details">
		{@render linkState()}
		{#if stats}
			<div class="gauge">
				<span class="gauge-label">{t('monitoring.cpu')}</span>
				<div class="gauge-track">
					<div
						class="gauge-fill"
						style="width:{stats.cpu}%;background-color:{cpuColor}"
					></div>
				</div>
				<span class="gauge-value" style="color:{cpuColor}">{stats.cpu}%</span>
			</div>

			<div class="gauge">
				<span class="gauge-label">{t('monitoring.ram')}</span>
				<div class="gauge-track">
					<div
						class="gauge-fill"
						style="width:{ramPercent}%;background-color:{ramColor}"
					></div>
				</div>
				<span class="gauge-value" style="color:{ramColor}">{ramPercent}%</span>
			</div>

			<div class="gauge">
				<span class="gauge-label">{t('monitoring.disk')}</span>
				<div class="gauge-track">
					<div
						class="gauge-fill"
						style="width:{stats.disk}%;background-color:{diskColor}"
					></div>
				</div>
				<span class="gauge-value" style="color:{diskColor}">{stats.disk}%</span>
			</div>

			<div class="net-stats">
				<span class="net-item">
					<svg width="10" height="10" viewBox="0 0 10 10" fill="none" class="net-icon down">
						<path d="M5 1v8M2 6l3 3 3-3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
					</svg>
					{netDown}
				</span>
				<span class="net-item">
					<svg width="10" height="10" viewBox="0 0 10 10" fill="none" class="net-icon up">
						<path d="M5 9V1M2 4l3-3 3 3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
					</svg>
					{netUp}
				</span>
			</div>

			{#if stats.temperature != null || stats.voltage != null || stats.uptime}
				<div class="health">
					{#if stats.temperature != null}
						<span class="health-item" title={t('monitoring.temperature')}>
							<span class="gauge-label">{t('monitoring.temp_short')}</span>
							<span class="health-value" style="color:{tempColor}">{Math.round(stats.temperature)}°C</span>
						</span>
					{/if}
					{#if stats.voltage != null}
						<span class="health-item voltage" title={t('monitoring.voltage')}>
							<span class="health-value">{stats.voltage.toFixed(1)} V</span>
						</span>
					{/if}
					{#if stats.uptime}
						<span class="health-item uptime" title={t('monitoring.uptime')}>
							<span class="gauge-label">{t('monitoring.uptime_short')}</span>
							<span class="health-value">{stats.uptime}</span>
						</span>
					{/if}
				</div>
			{/if}

			<!-- Per-session MCP controls live in the gap the bar already has between
			     the network stats and the user count. They belong on this row
			     because it is the one piece of chrome already scoped to the session
			     in front of you, and they render nothing when MCP is off or this
			     session is not shared. -->
			<McpSessionBar {sessionId} />
			<ShareBar />

			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<div
				class="users"
				onmouseenter={() => (showTooltip = true)}
				onmouseleave={() => (showTooltip = false)}
			>
				<span class="users-text">{usersText}</span>
				{#if showTooltip && usersList.length > 0}
					<div class="users-tooltip">
						{#each usersList as { entry, isYou }}
							<div class="tooltip-user" class:is-you={isYou}>
								<span class="tooltip-dot"></span>
								<span>{entry}</span>
								{#if isYou}<span class="you-tag">{t('monitoring.you')}</span>{/if}
							</div>
						{/each}
					</div>
				{/if}
			</div>
		{:else}
			<!-- A local shell has nothing to monitor and can still be shared. -->
			<span class="disconnected-text">{monitoringOff && connectionId ? t('monitoring.off') : unavailable ? t('monitoring.unavailable') : t('monitoring.not_connected')}</span>
			<ShareBar />
		{/if}
	</div>
	<div class="bar-end">
		<HeldKeysIndicator />
		<HistoryIndicator />
		<SyncAccountIndicator />
		<Clock />
	</div>
</div>
</div>

<style>
	.monitoring-wrap {
		container-type: inline-size;
	}

	.monitoring-bar {
		display: flex;
		align-items: center;
		--bar-gap: 16px;
		gap: var(--bar-gap);
		height: 32px;
		padding: 0 12px;
		background-color: var(--color-bg-secondary);
		border-top: 1px solid var(--color-border);
		font-family: var(--font-sans);
		overflow: visible;
	}

	.bar-details,
	.bar-end {
		display: flex;
		align-items: center;
		gap: var(--bar-gap);
	}

	.bar-details {
		flex: 1;
		min-width: 0;
	}

	.bar-end {
		flex: none;
	}

	.gauge {
		display: flex;
		flex-direction: row;
		align-items: center;
		gap: 6px;
		min-width: 0;
		flex-shrink: 0;
	}

	.gauge-label {
		font-size: 11px;
		line-height: 1;
		color: var(--color-text-secondary);
		flex-shrink: 0;
	}

	.gauge-track {
		width: 48px;
		height: 6px;
		border-radius: 9999px;
		background-color: var(--color-bg-primary);
		overflow: hidden;
		flex-shrink: 0;
	}

	.gauge-fill {
		height: 100%;
		border-radius: 9999px;
		transition: width var(--duration-default) var(--ease-default),
			background-color var(--duration-default) var(--ease-default);
	}

	.gauge-value {
		font-size: 11px;
		line-height: 1;
		font-family: var(--font-mono);
		min-width: 32px;
		text-align: right;
		flex-shrink: 0;
	}

	.net-stats {
		display: flex;
		align-items: center;
		gap: 10px;
		flex-shrink: 0;
	}

	.net-item {
		display: flex;
		align-items: center;
		gap: 3px;
		font-size: 0.625rem;
		font-variant-numeric: tabular-nums;
		color: var(--color-text-secondary);
		white-space: nowrap;
	}

	.net-icon {
		flex-shrink: 0;
	}

	.net-icon.down {
		color: var(--color-success, var(--color-success));
	}

	.net-icon.up {
		color: var(--color-accent, var(--color-accent));
	}

	/* The router's extras give way first: they clip rather than push the
	   gauges into each other, and drop out in narrower panes. */
	.health {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		overflow: hidden;
	}

	.health-item {
		display: flex;
		align-items: center;
		gap: 4px;
		white-space: nowrap;
	}

	.health-value {
		font-size: 11px;
		line-height: 1;
		font-family: var(--font-mono);
		color: var(--color-text-secondary);
	}

	.users {
		margin-left: auto;
		flex-shrink: 0;
		position: relative;
		cursor: default;
	}

	.users-text {
		font-size: 11px;
		line-height: 1;
		color: var(--color-text-secondary);
	}

	.users-tooltip {
		position: absolute;
		bottom: calc(100% + 8px);
		right: 0;
		width: max-content;
		padding: 8px 0;
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border);
		border-radius: 8px;
		box-shadow: var(--shadow-elevated);
		z-index: 100;
	}

	.tooltip-user {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 5px 12px;
		font-size: 11px;
		font-family: var(--font-mono);
		color: var(--color-text-secondary);
		white-space: nowrap;
	}

	.tooltip-user.is-you {
		color: var(--color-accent);
	}

	.tooltip-dot {
		width: 5px;
		height: 5px;
		border-radius: 50%;
		background-color: var(--color-success);
		flex-shrink: 0;
	}

	.you-tag {
		font-family: var(--font-sans);
		font-size: 10px;
		color: var(--color-accent);
		opacity: 0.7;
	}

	.disconnected {
		--bar-gap: var(--space-3);
	}

	.disconnected-text {
		flex: 1;
		min-width: 0;
		text-align: center;
		font-size: 11px;
		line-height: 1;
		color: var(--color-text-secondary);
	}

	.link {
		display: flex;
		align-items: center;
		gap: 6px;
		flex-shrink: 0;
		font-size: 11px;
		line-height: 1;
		white-space: nowrap;
		color: var(--color-text-secondary);
	}

	.link-dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background-color: var(--color-text-secondary);
		transition: background-color var(--duration-default) var(--ease-default);
	}

	.link.connected .link-dot {
		background-color: var(--color-success);
	}

	.link.down .link-dot {
		background-color: var(--color-danger);
	}

	.link.down .link-text {
		color: var(--color-danger);
	}

	.link.reconnecting .link-dot {
		background-color: var(--color-warning);
	}

	.monitoring-bar.stale .gauge,
	.monitoring-bar.stale .net-stats,
	.monitoring-bar.stale .health,
	.monitoring-bar.stale .users {
		opacity: 0.4;
		filter: grayscale(1);
	}

	/* A short screen (a phone on its side) gets the shorter bar. */
	@media (max-height: 480px) {
		.monitoring-bar {
			height: 26px;
		}
	}

	@container (max-width: 1100px) {
		.health-item.uptime {
			display: none;
		}
	}

	@container (max-width: 960px) {
		.health-item.voltage {
			display: none;
		}
	}

	/* Keep the status controls visible while the gauges scroll in narrow panes. */
	@container (max-width: 760px) {
		.bar-details {
			overflow-x: auto;
			scrollbar-width: none;
		}

		.bar-details::-webkit-scrollbar {
			display: none;
		}
	}

	@container (max-width: 640px) {
		.monitoring-bar {
			height: 26px;
			--bar-gap: 12px;
		}

		.gauge,
		.users {
			flex-shrink: 0;
		}

		.gauge-track {
			display: none;
		}

		.gauge-value {
			min-width: 0;
		}
	}
</style>
