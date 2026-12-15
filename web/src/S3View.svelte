<script lang="ts">
	// An S3 session in the web app: connects (asking for the secret key or
	// about the store's certificate when needed), then shows the file
	// browser on its buckets and objects, with share links for files.
	import { onDestroy, onMount, tick } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import FilesView from './FilesView.svelte';
	import { describedS3, trust, type HttpsSession } from './lib/https';
	import { wasm, WebS3 } from './lib/ssh';

	interface Props {
		session: HttpsSession;
		/** The tab's key (lib/https.ts `tabKey`). */
		sessionKey: string;
	}
	let { session, sessionKey }: Props = $props();

	const SECRET_NEEDED = 'S3_SECRET_NEEDED';
	const LOGIN_REFUSED = 'S3_LOGIN_REFUSED:';
	const UNTRUSTED_CERT = 'S3_UNTRUSTED_CERT:';

	type Stage =
		| { kind: 'connecting' }
		| { kind: 'secret'; error?: string }
		| { kind: 'cert'; fingerprint: string }
		| { kind: 'error'; message: string }
		| { kind: 'up'; s3: WebS3 };

	let stage = $state<Stage>({ kind: 'connecting' });
	let secret = $state('');
	let secretEl: HTMLInputElement | undefined = $state();
	let gone = false;

	async function connect(typed?: string) {
		stage = { kind: 'connecting' };
		try {
			await wasm();
			const s3 = (await WebS3.connect(await describedS3(session), session.opener, typed || undefined)) as WebS3;
			if (gone) {
				s3.free();
				return;
			}
			secret = '';
			stage = { kind: 'up', s3 };
		} catch (e) {
			if (gone) return;
			const msg = e instanceof Error ? e.message : String(e);
			if (msg === SECRET_NEEDED || msg.startsWith(LOGIN_REFUSED)) {
				stage = { kind: 'secret', error: msg.startsWith(LOGIN_REFUSED) ? msg.slice(LOGIN_REFUSED.length) : undefined };
				await tick();
				secretEl?.focus();
			} else if (msg.startsWith(UNTRUSTED_CERT)) {
				stage = { kind: 'cert', fingerprint: msg.slice(UNTRUSTED_CERT.length) };
			} else {
				stage = { kind: 'error', message: msg };
			}
		}
	}

	async function trustCert(fingerprint: string) {
		try {
			await trust('s3', sessionKey, fingerprint);
			await connect();
		} catch (e) {
			stage = { kind: 'error', message: e instanceof Error ? e.message : String(e) };
		}
	}

	onMount(() => void connect());

	onDestroy(() => {
		gone = true;
		if (stage.kind === 'up') {
			const s3 = stage.s3;
			void s3.close().finally(() => s3.free());
		}
	});
</script>

{#if stage.kind === 'up'}
	{#key stage.s3}
		<FilesView sftp={stage.s3} s3 />
	{/key}
{:else if stage.kind === 'connecting'}
	<p class="muted">{t('web.ssh_connecting')}</p>
{:else if stage.kind === 'secret'}
	<form
		class="card"
		onsubmit={(e) => {
			e.preventDefault();
			if (secret) void connect(secret);
		}}
	>
		<input bind:this={secretEl} type="password" placeholder={t('s3.secret_key')} aria-label={t('s3.secret_key')} autocomplete="off" data-1p-ignore bind:value={secret} />
		{#if stage.error}<p class="error">{stage.error}</p>{/if}
		<div class="row">
			<button class="primary" type="submit" disabled={!secret}>{t('web.connect')}</button>
		</div>
	</form>
{:else if stage.kind === 'cert'}
	{@const fingerprint = stage.fingerprint}
	<div class="card">
		<p>{t('s3.cert_untrusted')}</p>
		<p class="mono">{fingerprint}</p>
		<div class="row">
			<button class="primary" onclick={() => trustCert(fingerprint)}>{t('web.ssh_hostkey_trust')}</button>
			<button onclick={() => (stage = { kind: 'error', message: t('web.https_cert_refused') })}>{t('web.cancel')}</button>
		</div>
	</div>
{:else}
	<div class="card">
		<p class="error">{stage.message}</p>
		<button onclick={() => connect()}>{t('web.retry')}</button>
	</div>
{/if}

<style>
	.mono {
		font-family: ui-monospace, monospace;
		font-size: 12px;
		word-break: break-all;
	}
	.row {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
	}
</style>
