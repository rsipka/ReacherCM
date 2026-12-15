<script lang="ts">
	// The app's own Proxmox and server management pages, in a tab of the
	// web app. They keep their login on a tab object (desk/tabs.ts) and send
	// their commands to lib/https.ts, which runs the app's Rust code for them.
	import { onDestroy, untrack } from 'svelte';
	import ProxmoxPanel from '#lib/components/proxmox/ProxmoxPanel.svelte';
	import BmcPanel from '#lib/components/bmc/BmcPanel.svelte';
	import { addTab, removeTab, type Tab } from './desk/tabs';
	import { registerHttps, tabKey, unregisterHttps, type HttpsSession } from './lib/https';
	import { savedLogin } from './lib/ssh';

	interface Props {
		session: HttpsSession;
		title: string;
		active: boolean;
	}
	let { session, title, active }: Props = $props();

	// The tab's session never changes: it is a new tab for another one.
	const opened = untrack(() => ({ session, title, active }));
	const raw = opened.session.found.raw;
	const tabId = crypto.randomUUID();
	// The pages' session id: this tab's own, so its logins and consoles stay
	// apart from another tab of the same session.
	const sessionId = tabKey(String(raw.id), tabId);
	const params = {
		sessionId,
		host: String(raw.host ?? '').trim(),
		port: Number(raw.port) || 0,
		username: savedLogin(raw, opened.session.found.credentials, opened.session.found.folders).username || raw.username || ''
	};
	const tab = $state<Tab>({
		id: tabId,
		title: opened.title,
		sessionName: raw.name || opened.title,
		active: opened.active,
		reconnect: 0,
		...(opened.session.kind === 'proxmox' ? { proxmoxConnectParams: params } : { bmcConnectParams: params })
	});
	registerHttps(sessionId, opened.session);
	addTab(tab);

	$effect(() => {
		tab.active = active;
	});

	onDestroy(() => {
		removeTab(tab);
		unregisterHttps(sessionId);
	});
</script>

<div class="https">
	{#if session.kind === 'proxmox'}
		<ProxmoxPanel tab={tab as any} {active} />
	{:else}
		<BmcPanel tab={tab as any} {active} />
	{/if}
</div>

<style>
	.https {
		position: relative;
		flex: 1;
		min-height: 0;
		border: 1px solid var(--border);
		border-radius: 8px;
		overflow: hidden;
	}
</style>
