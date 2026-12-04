<!--
	Make a new SSH key pair.

	The key is made in Rust from the operating system's random source (see
	src-tauri/src/ssh/keygen.rs); nothing here touches key material. What comes
	back is the name, type, fingerprint and public key, which the last step
	shows so it can be copied to a server straight away.
-->
<script lang="ts">
	import { writeText } from '@tauri-apps/plugin-clipboard-manager';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { sshKeyGenerate, type KeyKind, type KeyScope, type StoredKeyInfo } from '#lib/ipc/sshkeys.js';
	import { savedCredentialCreate } from '#lib/ipc/savedCredentials.js';
	import Modal from '#lib/components/shared/Modal.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import Toggle from '#lib/components/shared/Toggle.svelte';
	import KeyDeviceChooser from './KeyDeviceChooser.svelte';

	interface Props {
		onclose: () => void;
		ongenerated: (key: StoredKeyInfo) => void;
	}
	let { onclose, ongenerated }: Props = $props();

	let name = $state('');
	let kind = $state<KeyKind>('ed25519');
	let passphrase = $state('');
	let repeat = $state('');
	let savePassphrase = $state(true);
	let scope = $state<KeyScope>('all');
	let devices = $state<string[]>([]);
	let makeCredential = $state(false);
	let username = $state('');
	let busy = $state(false);
	let error = $state<string | undefined>();
	let made = $state<StoredKeyInfo | null>(null);

	let mismatch = $derived(passphrase.length > 0 && repeat !== passphrase);
	let ready = $derived(
		!busy &&
			name.trim().length > 0 &&
			!mismatch &&
			(!makeCredential || username.trim().length > 0) &&
			(scope !== 'selected' || devices.length > 0)
	);

	async function generate(): Promise<void> {
		if (!ready) return;
		busy = true;
		error = undefined;
		try {
			const key = await sshKeyGenerate({
				name: name.trim(),
				kind,
				passphrase: passphrase || undefined,
				savePassphrase: passphrase ? savePassphrase : false,
				scope,
				devices: scope === 'selected' ? devices : undefined
			});
			if (makeCredential) {
				try {
					await savedCredentialCreate({
						name: name.trim(),
						username: username.trim(),
						authMethod: { type: 'Key', key_id: key.id }
					});
				} catch (e) {
					addToast(t('sshkeys.credential_failed', { error: String(e) }), 'warning');
				}
			}
			made = key;
			ongenerated(key);
		} catch (e) {
			error = String(e);
		} finally {
			busy = false;
		}
	}

	async function copyPublic(): Promise<void> {
		if (!made?.publicKey) return;
		await writeText(made.publicKey);
		addToast(t('sshkeys.public_copied'), 'success');
	}
</script>

<Modal open title={made ? t('sshkeys.generated_title') : t('sshkeys.generate_title')} maxWidth="540px" {onclose}>
	{#if made}
		<div class="form">
			<p class="explain">{t('sshkeys.generated_explain')}</p>
			<div class="fact"><span class="fact-label">{t('sshkeys.fingerprint')}</span><span class="mono">{made.fingerprint}</span></div>
			<div class="fact col">
				<span class="fact-label">{t('sshkeys.public_key')}</span>
				<textarea class="key-area mono" readonly rows="3" value={made.publicKey ?? ''}></textarea>
			</div>
		</div>
	{:else}
		<form class="form" onsubmit={(e) => { e.preventDefault(); void generate(); }}>
			<Input label={t('sshkeys.name')} bind:value={name} placeholder={t('sshkeys.name_placeholder')} disabled={busy} />

			<fieldset class="choice" disabled={busy}>
				<legend class="field-label">{t('sshkeys.type')}</legend>
				<label class="radio"><input type="radio" bind:group={kind} value="ed25519" /> <span><b>Ed25519</b> · {t('sshkeys.type_ed25519')}</span></label>
				<label class="radio"><input type="radio" bind:group={kind} value="p384" /> <span><b>ECDSA P-384</b> · {t('sshkeys.type_p384')}</span></label>
				<label class="radio"><input type="radio" bind:group={kind} value="p521" /> <span><b>ECDSA P-521</b> · {t('sshkeys.type_p521')}</span></label>
				<label class="radio"><input type="radio" bind:group={kind} value="rsa4096" /> <span><b>RSA 4096</b> · {t('sshkeys.type_rsa')}</span></label>
			</fieldset>

			<Input label={t('session.passphrase_optional')} type="password" bind:value={passphrase} placeholder={t('sshkeys.passphrase_hint')} disabled={busy} autocomplete="new-password" />
			{#if passphrase}
				<Input label={t('sshkeys.passphrase_repeat')} type="password" bind:value={repeat} disabled={busy} autocomplete="new-password" />
				{#if mismatch && repeat}<p class="warn">{t('sshkeys.passphrase_mismatch')}</p>{/if}
				<Toggle label={t('sshkeys.save_passphrase')} bind:checked={savePassphrase} disabled={busy} />
			{/if}

			<KeyDeviceChooser bind:scope bind:selected={devices} disabled={busy} />

			<Toggle label={t('sshkeys.make_credential')} bind:checked={makeCredential} disabled={busy} />
			{#if makeCredential}
				<Input label={t('sshkeys.username')} bind:value={username} placeholder="root" disabled={busy} autocapitalize="off" spellcheck={false} />
			{/if}

			<p class="note">{t('sshkeys.entropy_note')}</p>
			{#if kind === 'rsa4096'}<p class="note">{t('sshkeys.rsa_slow')}</p>{/if}
			{#if error}<p class="error" role="alert">{error}</p>{/if}
		</form>
	{/if}

	{#snippet actions()}
		{#if made}
			<Button variant="secondary" onclick={() => void copyPublic()}>{t('sshkeys.copy_public')}</Button>
			<Button variant="primary" onclick={onclose}>{t('sshkeys.done')}</Button>
		{:else}
			<Button variant="ghost" onclick={onclose} disabled={busy}>{t('common.cancel')}</Button>
			<Button variant="primary" onclick={() => void generate()} disabled={!ready}>
				{busy ? t('sshkeys.generating') : t('sshkeys.generate')}
			</Button>
		{/if}
	{/snippet}
</Modal>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.explain,
	.note {
		margin: 0;
		font-size: 0.75rem;
		line-height: 1.5;
		color: var(--color-text-secondary);
	}

	.choice {
		display: flex;
		flex-direction: column;
		gap: 6px;
		margin: 0;
		padding: 0;
		border: none;
	}

	.field-label,
	.fact-label {
		font-size: 0.75rem;
		font-weight: 500;
		color: var(--color-text-secondary);
		margin-bottom: 2px;
	}

	.radio {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		cursor: pointer;
	}

	.fact {
		display: flex;
		gap: 8px;
		align-items: baseline;
		font-size: 0.8125rem;
		color: var(--color-text-primary);
		min-width: 0;
	}

	.fact.col {
		flex-direction: column;
		align-items: stretch;
	}

	.mono {
		font-family: var(--font-mono, monospace);
		word-break: break-all;
	}

	.key-area {
		width: 100%;
		padding: 8px 10px;
		border-radius: var(--radius-btn);
		border: 1px solid var(--color-border);
		background: var(--color-bg-primary);
		color: var(--color-text-primary);
		font-size: 0.75rem;
		line-height: 1.5;
		resize: none;
	}

	.warn,
	.error {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--color-danger);
	}
</style>
