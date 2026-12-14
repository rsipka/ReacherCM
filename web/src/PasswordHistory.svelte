<!--
	The passwords a session or saved credential used before, under its
	password field, as in the app: each hidden until its eye is pressed, with
	Use (puts it back in the field; saved with the rest of the form) and
	Copy, and Clear history. Shows nothing when there is none.
-->
<script lang="ts">
	import { t } from '../../src/lib/i18n';

	export interface PastPassword {
		password: string;
		replaced_at: number;
	}

	interface Props {
		entries: PastPassword[];
		/** Put an old password back in the form's password field. */
		onuse: (password: string) => void;
		/** Forget them (written straight away, as in the app). */
		onclear: () => Promise<void>;
		disabled?: boolean;
	}
	let { entries, onuse, onclear, disabled = false }: Props = $props();

	let expanded = $state(false);
	let shown = $state<Record<number, boolean>>({});
	let used = $state<number | null>(null);
	let copied = $state<number | null>(null);
	let confirming = $state(false);
	let busy = $state(false);

	function when(seconds: number): string {
		return new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
	}

	async function copy(i: number) {
		await navigator.clipboard?.writeText(entries[i].password).catch(() => undefined);
		copied = i;
		setTimeout(() => copied === i && (copied = null), 1500);
	}

	async function clear() {
		busy = true;
		try {
			await onclear();
			confirming = false;
		} finally {
			busy = false;
		}
	}
</script>

{#if entries.length > 0}
	<div class="history">
		<button type="button" class="toggle" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
			<span class="chevron" class:open={expanded} aria-hidden="true">›</span>
			{t('password_history.title', { count: String(entries.length) })}
		</button>
		{#if expanded}
			<ul>
				{#each entries as entry, i (entry.replaced_at + ':' + i)}
					<li>
						<span class="when" title={t('password_history.replaced_at')}>{when(entry.replaced_at)}</span>
						<span class="value">
							<input type={shown[i] ? 'text' : 'password'} value={entry.password} readonly aria-label={t('password_history.old_password')} />
							<button type="button" class="eye" aria-pressed={!!shown[i]} aria-label={t('password_history.old_password')} onclick={() => (shown = { ...shown, [i]: !shown[i] })}>
								<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
									<path d="M1 12s4-7 11-7 11 7 11 7-4 7-11 7S1 12 1 12z" /><circle cx="12" cy="12" r="3" />
									{#if shown[i]}<path d="M3 3l18 18" />{/if}
								</svg>
							</button>
						</span>
						<button type="button" class="action" {disabled} onclick={() => void copy(i)}>{copied === i ? t('password_history.copied') : t('password_history.copy')}</button>
						<button type="button" class="action" {disabled} onclick={() => { onuse(entry.password); used = i; }}>{used === i ? t('password_history.restored') : t('password_history.use')}</button>
					</li>
				{/each}
			</ul>
			<p class="hint">{t('password_history.hint')}</p>
			<div class="clear">
				{#if confirming}
					<span>{t('password_history.clear_confirm')}</span>
					<button type="button" class="action danger" disabled={disabled || busy} onclick={() => void clear()}>{t('password_history.clear')}</button>
					<button type="button" class="action" onclick={() => (confirming = false)}>{t('web.cancel')}</button>
				{:else}
					<button type="button" class="action" {disabled} onclick={() => (confirming = true)}>{t('password_history.clear')}</button>
				{/if}
			</div>
		{/if}
	</div>
{/if}

<style>
	.history {
		font-size: 12px;
		margin-top: 2px;
	}
	.toggle {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		padding: 2px 0;
		border: none;
		background: none;
		color: var(--text-2);
		font-size: 12px;
	}
	.chevron {
		display: inline-block;
		transition: transform 0.15s;
	}
	.chevron.open {
		transform: rotate(90deg);
	}
	ul {
		list-style: none;
		margin: 6px 0 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	li {
		display: flex;
		align-items: center;
		gap: 6px;
		flex-wrap: wrap;
	}
	.when {
		min-width: 9.5em;
		color: var(--text-2);
	}
	.value {
		position: relative;
		flex: 1 1 8em;
		min-width: 0;
	}
	.value input {
		width: 100%;
		box-sizing: border-box;
		padding: 3px 28px 3px 6px;
		font-family: ui-monospace, monospace;
		font-size: 12px;
	}
	.eye {
		position: absolute;
		right: 2px;
		top: 50%;
		transform: translateY(-50%);
		border: none;
		background: none;
		padding: 3px;
		color: var(--text-2);
		display: grid;
	}
	.action {
		padding: 3px 8px;
		font-size: 12px;
	}
	.danger {
		color: var(--danger);
		border-color: var(--danger);
	}
	.hint {
		margin: 6px 0 4px;
		color: var(--text-2);
	}
	.clear {
		display: flex;
		align-items: center;
		gap: 6px;
	}
</style>
