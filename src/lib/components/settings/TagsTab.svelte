<script lang="ts">
	/**
	 * Settings > Tags: every tag in use, and how each looks (a coloured
	 * circle, square or hexagon beside the item, or nothing). The looks are
	 * kept per vault: your own, and each shared vault's, which everyone in
	 * that vault sees. Rename and Remove change the tag on every item.
	 */
	import TagMarker from '#lib/components/tags/TagMarker.svelte';
	import { getVaults } from '#lib/state/vault.svelte.js';
	import { refreshTagStyles, reportTags, saveTagStyles, stylesOf, tagSources } from '#lib/state/tags.svelte.js';
	import { removeTagEverywhere, renameTagEverywhere } from '#lib/state/tag-actions.js';
	import { countTags, tagColorCss, tagKey, TAG_SHAPES, type TagShape, type TagStyle } from '#lib/sessions/tags.js';
	import { folderColors } from '#lib/data/folder-icons.js';
	import { addToast } from '#lib/state/toasts.svelte.js';
	import { ask } from '#lib/state/ask.svelte.js';
	import { t } from '#lib/state/i18n.svelte.js';
	import { requestSessionAction } from '#lib/state/palette.svelte.js';
	import { savedCredentialList } from '#lib/ipc/savedCredentials.js';
	import { sshKeyList } from '#lib/ipc/sshkeys.js';
	import { sessionList } from '#lib/ipc/sessions.js';

	/** '' for your own looks, else a vault id. */
	let vaultChoice = $state('');
	let vaultId = $derived(vaultChoice || null);
	let vaults = $derived([...getVaults().values()].filter((v) => !v.name.startsWith('__')));

	let styles = $derived(stylesOf(vaultId));
	let counts = $derived(countTags(Object.values(tagSources()).flat()));
	/** Tags some session has: those can open all their sessions. */
	let sessionTags = $derived(new Set((tagSources().sessions ?? []).flat().map(tagKey)));
	let filter = $state('');

	interface Row {
		name: string;
		count: number;
		style: TagStyle | null;
	}

	/** Styled tags in their order, then the rest by name. */
	let rows = $derived.by((): Row[] => {
		const out: Row[] = styles.map((s) => ({
			name: s.name,
			count: counts.find((c) => tagKey(c.name) === tagKey(s.name))?.count ?? 0,
			style: s
		}));
		for (const c of counts) {
			if (!out.some((r) => tagKey(r.name) === tagKey(c.name))) out.push({ name: c.name, count: c.count, style: null });
		}
		const q = filter.trim().toLowerCase();
		return q ? out.filter((r) => r.name.toLowerCase().includes(q)) : out;
	});

	let busy = $state(false);
	let renaming = $state<string | null>(null);
	let renameTo = $state('');
	let colorFor = $state<string | null>(null);
	let newTag = $state('');

	async function save(next: TagStyle[]): Promise<void> {
		try {
			await saveTagStyles(vaultId, next);
		} catch (e) {
			addToast(String(e), 'error');
		}
	}

	function withStyle(name: string, change: Partial<TagStyle>): TagStyle[] {
		const i = styles.findIndex((s) => tagKey(s.name) === tagKey(name));
		if (i >= 0) return styles.map((s, j) => (j === i ? { ...s, ...change } : s));
		return [...styles, { name, shape: 'circle', color: null, ...change }];
	}

	function setShape(name: string, shape: TagShape): void {
		void save(withStyle(name, { shape }));
	}

	function setColor(name: string, color: string | null): void {
		const s = styles.find((x) => tagKey(x.name) === tagKey(name));
		// A colour picked for an unstyled tag gives it a circle.
		void save(withStyle(name, { color, shape: s?.shape && s.shape !== 'none' ? s.shape : 'circle' }));
		colorFor = null;
	}

	function move(name: string, by: number): void {
		const i = styles.findIndex((s) => tagKey(s.name) === tagKey(name));
		const j = i + by;
		if (i < 0 || j < 0 || j >= styles.length) return;
		const next = [...styles];
		[next[i], next[j]] = [next[j], next[i]];
		void save(next);
	}

	function forget(name: string): void {
		void save(styles.filter((s) => tagKey(s.name) !== tagKey(name)));
	}

	function addTag(): void {
		const name = newTag.trim().replace(/,/g, '');
		if (!name) return;
		newTag = '';
		if (styles.some((s) => tagKey(s.name) === tagKey(name))) return;
		void save([...styles, { name, shape: 'circle', color: null }]);
	}

	async function rename(from: string): Promise<void> {
		const to = renameTo.trim().replace(/,/g, '');
		renaming = null;
		if (!to || to === from) return;
		busy = true;
		try {
			const r = await renameTagEverywhere(from, to);
			// The look moves with the name, in every vault that has one.
			for (const v of [null, ...vaults.map((x) => x.id)]) {
				const list = stylesOf(v);
				if (!list.some((s) => tagKey(s.name) === tagKey(from))) continue;
				const merged = list.some((s) => tagKey(s.name) === tagKey(to) && tagKey(to) !== tagKey(from))
					? list.filter((s) => tagKey(s.name) !== tagKey(from))
					: list.map((s) => (tagKey(s.name) === tagKey(from) ? { ...s, name: to } : s));
				await saveTagStyles(v, merged).catch(() => {});
			}
			report(r, 'tags.renamed', { from, to });
		} finally {
			busy = false;
			void refreshTagStyles();
			void refreshCounts();
		}
	}

	async function remove(name: string, count: number): Promise<void> {
		if (!(await ask(t('tags.remove_confirm', { tag: name, count: String(count) }), { confirmLabel: t('tags.remove') }))) return;
		busy = true;
		try {
			const r = await removeTagEverywhere(name);
			for (const v of [null, ...vaults.map((x) => x.id)]) {
				const list = stylesOf(v);
				if (list.some((s) => tagKey(s.name) === tagKey(name))) {
					await saveTagStyles(v, list.filter((s) => tagKey(s.name) !== tagKey(name))).catch(() => {});
				}
			}
			report(r, 'tags.removed', { tag: name });
		} finally {
			busy = false;
			void refreshCounts();
		}
	}

	function report(r: { changed: number; failed: number }, key: string, vars: Record<string, string>): void {
		addToast(t(key, { ...vars, count: String(r.changed) }), 'success');
		if (r.failed) addToast(t('tags.some_failed', { count: String(r.failed) }), 'warning');
	}

	/** Counts for lists that may not be on screen. */
	async function refreshCounts(): Promise<void> {
		await Promise.all([
			sessionList().then((l) => reportTags('sessions', l.map((x) => x.tags))).catch(() => {}),
			savedCredentialList().then((l) => reportTags('credentials', l.map((x) => x.tags ?? []))).catch(() => {}),
			sshKeyList().then((l) => reportTags('keys', l.map((x) => x.tags ?? []))).catch(() => {})
		]);
	}

	$effect(() => {
		void refreshCounts();
	});
</script>

<div class="tags-tab">
	<p class="hint">{t('tags.page_hint')}</p>

	<div class="top">
		<label class="vault-pick">
			<span>{t('tags.looks_for')}</span>
			<select bind:value={vaultChoice}>
				<option value="">{t('tags.own_looks')}</option>
				{#each vaults as v (v.id)}
					<option value={v.id}>{v.name}</option>
				{/each}
			</select>
		</label>
		<input class="filter" type="search" placeholder={t('tags.filter')} bind:value={filter} />
	</div>
	{#if vaultId}<p class="hint small">{t('tags.shared_hint')}</p>{/if}

	{#if rows.length === 0}
		<p class="empty">{t('tags.none')}</p>
	{:else}
		<ul class="rows" aria-busy={busy}>
			{#each rows as row (tagKey(row.name))}
				{@const shape = row.style?.shape ?? 'none'}
				{@const styledIndex = styles.findIndex((s) => tagKey(s.name) === tagKey(row.name))}
				<li class="row">
					<span class="preview">
						{#if shape !== 'none'}<TagMarker {shape} color={row.style?.color} size={12} />{/if}
					</span>
					{#if renaming === row.name}
						<input
							class="rename"
							bind:value={renameTo}
							onkeydown={(e) => {
								if (e.key === 'Enter') void rename(row.name);
								else if (e.key === 'Escape') renaming = null;
							}}
							onblur={() => void rename(row.name)}
						/>
					{:else}
						<span class="name" title={row.name}>{row.name}</span>
					{/if}
					<span class="count" title={t('tags.used_by', { count: String(row.count) })}>{row.count}</span>
					<select
						class="shape"
						aria-label={t('tags.shape')}
						value={shape}
						disabled={busy}
						onchange={(e) => setShape(row.name, e.currentTarget.value as TagShape)}
					>
						{#each TAG_SHAPES as s (s)}
							<option value={s}>{t(`tags.shape_${s}`)}</option>
						{/each}
					</select>
					<button
						type="button"
						class="swatch"
						aria-label={t('tags.color')}
						title={t('tags.color')}
						disabled={busy}
						style:background={tagColorCss(row.style?.color) ?? 'var(--color-text-secondary)'}
						onclick={() => (colorFor = colorFor === row.name ? null : row.name)}
					></button>
					<span class="order">
						<button type="button" aria-label={t('tags.move_up')} title={t('tags.move_up')} disabled={busy || styledIndex <= 0} onclick={() => move(row.name, -1)}>↑</button>
						<button type="button" aria-label={t('tags.move_down')} title={t('tags.move_down')} disabled={busy || styledIndex < 0 || styledIndex >= styles.length - 1} onclick={() => move(row.name, 1)}>↓</button>
					</span>
					<span class="actions">
						{#if sessionTags.has(tagKey(row.name))}
							<button type="button" title={t('tags.open_all_tagged', { tag: row.name })} disabled={busy} onclick={() => { window.dispatchEvent(new CustomEvent('reach:close-settings')); requestSessionAction({ kind: 'open-tagged', tag: row.name }); }}>{t('tags.open')}</button>
							<button type="button" title={t('tags.run_on_tagged', { tag: row.name })} disabled={busy} onclick={() => { window.dispatchEvent(new CustomEvent('reach:close-settings')); requestSessionAction({ kind: 'run-tagged', tag: row.name }); }}>{t('tags.run')}</button>
						{/if}
						<button type="button" disabled={busy || row.count === 0} onclick={() => { renaming = row.name; renameTo = row.name; }}>{t('tags.rename')}</button>
						{#if row.count > 0}
							<button type="button" class="danger" disabled={busy} onclick={() => void remove(row.name, row.count)}>{t('tags.remove')}</button>
						{:else if row.style}
							<button type="button" disabled={busy} onclick={() => forget(row.name)}>{t('tags.forget')}</button>
						{/if}
					</span>
					{#if colorFor === row.name}
						<div class="palette">
							<button type="button" class="swatch none" title={t('folder.icon_color_default')} aria-label={t('folder.icon_color_default')} onclick={() => setColor(row.name, null)}></button>
							{#each folderColors as c (c.key)}
								<button
									type="button"
									class="swatch"
									class:picked={row.style?.color === c.key}
									style:background={c.hex}
									title={c.key}
									aria-label={c.key}
									onclick={() => setColor(row.name, c.key)}
								></button>
							{/each}
							<label class="custom" title={t('tags.color_custom')}>
								<input
									type="color"
									value={tagColorCss(row.style?.color) ?? '#94a3b8'}
									onchange={(e) => setColor(row.name, e.currentTarget.value.toLowerCase())}
								/>
								{t('tags.color_custom')}
							</label>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}

	<div class="add">
		<input
			placeholder={t('tags.add_placeholder')}
			bind:value={newTag}
			onkeydown={(e) => {
				if (e.key === 'Enter') addTag();
			}}
		/>
		<button type="button" disabled={!newTag.trim()} onclick={addTag}>{t('tags.add')}</button>
	</div>
</div>

<style>
	.tags-tab {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.hint {
		margin: 0;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	.hint.small {
		font-size: var(--text-2xs);
	}

	.top {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		align-items: center;
	}

	.vault-pick {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: var(--text-xs);
		color: var(--color-text-secondary);
	}

	select,
	input {
		font: inherit;
		font-size: var(--text-xs);
		color: var(--color-text-primary);
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: 4px;
		padding: 4px 6px;
	}

	.filter {
		flex: 1 1 140px;
	}

	.empty {
		font-size: var(--text-xs);
		color: var(--color-text-tertiary);
	}

	.rows {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
	}

	.row {
		display: grid;
		grid-template-columns: 16px minmax(60px, 1fr) auto auto auto auto auto;
		align-items: center;
		gap: 8px;
		padding: 5px 2px;
		border-bottom: 1px solid var(--color-border);
	}

	.preview {
		display: inline-flex;
		justify-content: center;
	}

	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: var(--text-sm, 0.8125rem);
	}

	.count {
		min-width: 2ch;
		text-align: right;
		font-size: var(--text-2xs);
		color: var(--color-text-tertiary);
	}

	button {
		font: inherit;
		font-size: var(--text-xs);
		color: var(--color-text-primary);
		background: transparent;
		border: 1px solid var(--color-border-strong);
		border-radius: 4px;
		padding: 3px 8px;
		cursor: pointer;
	}

	button:disabled {
		opacity: 0.4;
		cursor: default;
	}

	button.danger {
		color: var(--color-danger);
	}

	.order button {
		padding: 3px 5px;
	}

	.actions {
		display: inline-flex;
		gap: 4px;
	}

	.swatch {
		width: 18px;
		height: 18px;
		padding: 0;
		border-radius: 50%;
	}

	.swatch.none {
		background: transparent;
		border-style: dashed;
	}

	.swatch.picked {
		outline: 2px solid var(--color-accent);
		outline-offset: 1px;
	}

	.palette {
		grid-column: 1 / -1;
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		align-items: center;
		padding: 4px 0 2px 24px;
	}

	.custom {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: var(--text-2xs);
		color: var(--color-text-secondary);
	}

	.custom input {
		width: 26px;
		height: 20px;
		padding: 0;
	}

	.add {
		display: flex;
		gap: 6px;
	}

	.add input {
		flex: 1;
	}

	/* Phones: name and its controls on two lines. */
	@media (max-width: 560px) {
		.row {
			grid-template-columns: 16px 1fr auto auto;
		}

		.order,
		.actions {
			grid-column: 2 / -1;
		}
	}
</style>
