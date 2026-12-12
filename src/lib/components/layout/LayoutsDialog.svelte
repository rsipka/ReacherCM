<script lang="ts">
	/**
	 * Saved split layouts: save the split on screen under a name, open or
	 * delete one saved before (see #lib/state/layouts). On a desktop, "All
	 * windows" saves a workspace instead: every window, each on its screen.
	 */
	import Modal from '#lib/components/shared/Modal.svelte';
	import Button from '#lib/components/shared/Button.svelte';
	import Input from '#lib/components/shared/Input.svelte';
	import Toggle from '#lib/components/shared/Toggle.svelte';
	import { t } from '#lib/state/i18n.svelte.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { getLayouts, canSaveLayout, canSaveWorkspace, saveLayout, saveWorkspace, deleteLayout, openLayout } from '#lib/state/layouts.svelte.js';
	import { otherWindows, monitorList } from '#lib/state/windows.svelte.js';
	import { savedLeaves, type SavedLayout, type SavedLeaf } from '#lib/terminal/layouts.js';
	import { workspaceLeaves, describeWorkspace } from '#lib/terminal/workspaces.js';
	import type { MonitorInfo } from '#lib/terminal/float-windows.js';

	interface Props {
		open: boolean;
		onclose: () => void;
	}

	let { open, onclose }: Props = $props();

	let name = $state('');
	let layouts = $derived(getLayouts());
	/** Save every window with its screen, not only the split on screen. */
	let allWindows = $state(false);
	let canSplit = $derived(open && canSaveLayout());
	let canWindows = $derived(open && canSaveWorkspace());
	let canSave = $derived(allWindows ? canWindows : canSplit);
	let replacing = $derived(layouts.some((l) => l.name.toLowerCase() === name.trim().toLowerCase()));
	let saving = $state(false);
	/** The screens connected now, to say which a workspace misses. */
	let monitors = $state<MonitorInfo[] | null>(null);

	// Opened: "All windows" starts on when floating windows are open, and the screens are read.
	$effect(() => {
		if (!open || !canSaveWorkspace()) return;
		void otherWindows().then((w) => {
			if (w.some((x) => x.label !== 'main')) allWindows = true;
		});
		void monitorList().then((m) => (monitors = m));
	});

	async function save(): Promise<void> {
		const n = name.trim();
		if (!canSave || !n || saving) return;
		saving = true;
		try {
			const ok = allWindows ? await saveWorkspace(n) : saveLayout(n);
			if (ok) {
				addToast(t('layouts.saved', { name: n }), 'success');
				name = '';
			} else if (allWindows) {
				addToast(t('layouts.windows_empty'), 'info');
			}
		} finally {
			saving = false;
		}
	}

	function leafName(leaf: SavedLeaf): string {
		return 'session' in leaf ? (leaf.name ?? t('layouts.session')) : leaf.wslDistro ? `WSL ${leaf.wslDistro}` : t('layouts.local');
	}

	function panes(l: SavedLayout): string {
		const leaves = l.workspace ? workspaceLeaves(l.workspace) : l.tree ? savedLeaves(l.tree) : [];
		return leaves.map(leafName).join(' · ');
	}

	function windowsOf(l: SavedLayout): string {
		if (!l.workspace) return '';
		const d = describeWorkspace(l.workspace, monitors);
		const text = t('layouts.windows_screens', { windows: String(d.windows), screens: String(d.screens) });
		return d.missing ? `${text} · ${t('layouts.screens_missing', { count: String(d.missing) })}` : text;
	}
</script>

<Modal {open} {onclose} title={t('layouts.title')} maxWidth="480px">
	<section class="save">
		{#if canWindows}
			<div class="scope">
				<Toggle bind:checked={allWindows} label={t('layouts.all_windows')} />
				<span class="hint small">{t('layouts.all_windows_desc')}</span>
			</div>
		{/if}
		{#if canSave}
			<form
				class="row"
				onsubmit={(e) => {
					e.preventDefault();
					void save();
				}}
			>
				<div class="grow">
					<Input label={allWindows ? t('layouts.save_windows_label') : t('layouts.save_label')} placeholder={t('layouts.name_placeholder')} bind:value={name} />
				</div>
				<Button type="submit" disabled={!name.trim() || saving}>{replacing ? t('layouts.replace') : t('common.save')}</Button>
			</form>
		{:else}
			<p class="hint">{t('layouts.save_hint')}</p>
		{/if}
	</section>

	{#if layouts.length === 0}
		<p class="hint">{t('layouts.empty')}</p>
	{:else}
		<ul class="list">
			{#each layouts as l (l.id)}
				<li>
					<div class="info">
						<span class="name">{l.name}</span>
						{#if l.workspace}<span class="panes windows">{windowsOf(l)}</span>{/if}
						<span class="panes">{panes(l)}</span>
					</div>
					<Button
						size="sm"
						onclick={() => {
							onclose();
							openLayout(l.id);
						}}>{t('layouts.open')}</Button
					>
					<Button size="sm" variant="ghost" onclick={() => deleteLayout(l.id)}>{t('common.delete')}</Button>
				</li>
			{/each}
		</ul>
	{/if}
	<p class="note">{t('layouts.note')}</p>
</Modal>

<style>
	.save {
		margin-bottom: 16px;
	}

	.scope {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin-bottom: 10px;
	}

	.hint.small {
		margin: 0;
		font-size: var(--text-xs, 12px);
	}

	.windows {
		color: var(--color-accent, var(--color-text-secondary));
	}

	.row {
		display: flex;
		align-items: flex-end;
		gap: 8px;
	}

	.grow {
		flex: 1;
		min-width: 0;
	}

	.hint,
	.note {
		margin: 0 0 12px;
		color: var(--color-text-secondary);
		font-size: var(--text-sm);
	}

	.note {
		margin: 12px 0 0;
		font-size: var(--text-xs, 12px);
	}

	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.list li {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 10px;
		border: 1px solid var(--color-border);
		border-radius: 6px;
	}

	.info {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}

	.name {
		font-weight: 600;
		color: var(--color-text-primary);
	}

	.panes {
		color: var(--color-text-secondary);
		font-size: var(--text-sm);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
</style>
