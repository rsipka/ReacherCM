<script lang="ts">
	// The app's own Proxmox, server management, MQTT and Kubernetes pages,
	// in a tab of the web app. They keep their connection on a tab object
	// (desk/tabs.ts) and send their commands to lib/https.ts, which runs the
	// app's Rust code for them. S3 opens in the web app's file browser.
	import { onDestroy, untrack } from 'svelte';
	import ProxmoxPanel from '#lib/components/proxmox/ProxmoxPanel.svelte';
	import BmcPanel from '#lib/components/bmc/BmcPanel.svelte';
	import MqttPanel from '#lib/components/mqtt/MqttPanel.svelte';
	import K8sPage from '#lib/components/k8s/K8sPage.svelte';
	import S3View from './S3View.svelte';
	import { addTab, removeTab, type Tab } from './desk/tabs';
	import { httpsPort, registerHttps, unregisterHttps, type HttpsSession } from './lib/https';
	import { savedLogin } from './lib/ssh';

	interface Props {
		session: HttpsSession;
		/** The tab's own key (lib/https.ts tabKey); its view logs out with it. */
		loginKey: string;
		title: string;
		active: boolean;
	}
	let { session, loginKey, title, active }: Props = $props();

	// The tab's session never changes: it is a new tab for another one.
	const opened = untrack(() => ({ session, loginKey, title, active }));
	const raw = opened.session.found.raw;
	const kind = opened.session.kind;
	// The pages' session id: this tab's own, so its logins and consoles stay
	// apart from another tab of the same session.
	const sessionId = opened.loginKey;
	const params = {
		sessionId,
		host: String(raw.host ?? '').trim(),
		port: kind === 'proxmox' || kind === 'bmc' ? Number(raw.port) || 0 : httpsPort(kind, raw),
		username: savedLogin(raw, opened.session.found.credentials, opened.session.found.folders).username || raw.username || ''
	};
	const tab = $state<Tab>({
		// The login key: lib/https.ts finds a cluster's showing tab by it.
		id: sessionId,
		title: opened.title,
		sessionName: raw.name || opened.title,
		active: opened.active,
		reconnect: 0,
		...(kind === 'proxmox'
			? { proxmoxConnectParams: params }
			: kind === 'bmc'
				? { bmcConnectParams: params }
				: kind === 'mqtt'
					? { mqttConnectParams: params }
					: kind === 'k8s'
						? { k8sClusterId: String(raw.id) }
						: {})
	});
	registerHttps(sessionId, opened.session);
	addTab(tab);

	$effect(() => {
		tab.active = active;
	});

	onDestroy(() => {
		removeTab(tab);
		// SessionView waits for this logout before it closes the route.
		void unregisterHttps(sessionId);
	});
</script>

<div class="https">
	{#if kind === 'proxmox'}
		<ProxmoxPanel tab={tab as any} {active} />
	{:else if kind === 'bmc'}
		<BmcPanel tab={tab as any} {active} />
	{:else if kind === 'mqtt'}
		<MqttPanel tab={tab as any} {active} />
	{:else if kind === 'k8s'}
		<K8sPage tab={tab as any} />
	{:else}
		<div class="files"><S3View session={opened.session} sessionKey={sessionId} /></div>
	{/if}
</div>

<style>
	/* The web app pads every button; the app's icon buttons have a fixed size. */
	.https :global(button.icon) {
		padding: 0;
	}
	.files {
		position: absolute;
		inset: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px;
		overflow: auto;
	}
	.https {
		position: relative;
		flex: 1;
		min-height: 0;
		border: 1px solid var(--border);
		border-radius: 8px;
		overflow: hidden;
	}
</style>
