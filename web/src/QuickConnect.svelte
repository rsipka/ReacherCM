<!--
	Quick Connect: a host that is not saved, opened in a tab as the app's
	Quick Connect does. Nothing is written to a vault; the tab asks for the
	Reacher Link agent, and for the login when none is typed here.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';

	interface Props {
		onconnect: (raw: Record<string, any>) => void;
		oncancel: () => void;
	}
	let { onconnect, oncancel }: Props = $props();

	const KINDS: [string, string, number][] = [
		['ssh', 'SSH', 22],
		['telnet', 'Telnet', 23],
		['rdp', 'RDP', 3389],
		['vnc', 'VNC', 5900]
	];
	let kind = $state('ssh');
	let host = $state('');
	let port = $state('');
	let username = $state('');
	let password = $state('');
	let domain = $state('');

	const defaultPort = $derived(KINDS.find(([k]) => k === kind)?.[2] ?? 22);

	/** "user@host:port" typed into the host field is split up, as the app does. */
	function parts(): { host: string; port: number; username: string } {
		let h = host.trim();
		let user = username.trim();
		const at = h.lastIndexOf('@');
		if (at > 0) {
			if (!user) user = h.slice(0, at);
			h = h.slice(at + 1);
		}
		let p = Number(port) || 0;
		const v6 = /^\[(.+)\](?::(\d+))?$/.exec(h);
		if (v6) {
			h = v6[1];
			if (!p && v6[2]) p = Number(v6[2]);
		} else if ((h.match(/:/g) ?? []).length === 1) {
			const [name, num] = h.split(':');
			h = name;
			if (!p && /^\d+$/.test(num)) p = Number(num);
		}
		return { host: h, port: p > 0 && p < 65536 ? p : defaultPort, username: user };
	}

	function submit(event: SubmitEvent) {
		event.preventDefault();
		const p = parts();
		if (!p.host) return;
		const raw: Record<string, any> = {
			id: `quick-${crypto.randomUUID()}`,
			name: p.username ? `${p.username}@${p.host}` : p.host,
			host: p.host,
			port: p.port,
			username: p.username,
			tags: [],
			auth_method: password ? { type: 'Password', password } : { type: 'Password' }
		};
		if (kind !== 'ssh') raw.kind = kind;
		if (kind === 'rdp' && domain.trim()) raw.domain = domain.trim();
		onconnect(raw);
	}
</script>

<form class="editor card" onsubmit={submit}>
	<h2>{t('session.quick_connect')}</h2>
	<label>
		<span class="label">{t('session.protocol')}</span>
		<select bind:value={kind}>
			{#each KINDS as [k, label] (k)}<option value={k}>{label}</option>{/each}
		</select>
	</label>
	<div class="pair">
		<label class="grow">
			<span class="label">{t('session.host')}</span>
			<!-- svelte-ignore a11y_autofocus -->
			<input bind:value={host} autofocus required autocapitalize="off" autocomplete="off" spellcheck="false" placeholder="user@server.example.com" />
		</label>
		<label class="port">
			<span class="label">{t('session.port')}</span>
			<input bind:value={port} inputmode="numeric" placeholder={String(defaultPort)} />
		</label>
	</div>
	{#if kind !== 'vnc'}
		<label>
			<span class="label">{t('session.username_optional')}</span>
			<input bind:value={username} autocapitalize="off" autocomplete="off" data-1p-ignore spellcheck="false" />
		</label>
	{/if}
	<label>
		<span class="label">{t('session.password_optional')}</span>
		<input type="password" bind:value={password} autocomplete="off" data-1p-ignore />
	</label>
	{#if kind === 'rdp'}
		<label>
			<span class="label">{t('session.rdp_domain')}</span>
			<input bind:value={domain} autocapitalize="off" autocomplete="off" spellcheck="false" />
		</label>
	{/if}
	{#if kind === 'telnet'}<p class="hint">{t('quick_connect.telnet_hint')}</p>{/if}
	<p class="hint">{t('web.quick_hint')}</p>
	<div class="row">
		<button class="primary" type="submit" disabled={!host.trim()}>{t('session.connect')}</button>
		<button type="button" onclick={oncancel}>{t('web.cancel')}</button>
	</div>
</form>

<style>
	h2,
	p {
		margin: 0;
	}
	label {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.label {
		font-size: 12px;
		color: var(--text-2);
	}
	.pair {
		display: flex;
		gap: 8px;
	}
	.grow {
		flex: 1;
		min-width: 0;
	}
	.port {
		width: 90px;
	}
	.hint {
		font-size: 12px;
		color: var(--text-2);
	}
	.row {
		display: flex;
		gap: 8px;
	}
</style>
