<script lang="ts">
	/**
	 * Tags as chips with a field to add more: Enter, comma or Tab adds what
	 * was typed, Backspace in an empty field takes the last one off. Known
	 * tags are suggested as you type, with their marker.
	 */
	import TagMarker from './TagMarker.svelte';
	import { knownTags, tagMarkers } from '#lib/state/tags.svelte.js';
	import { hasTag, parseTags } from '#lib/sessions/tags.js';
	import { t } from '#lib/state/i18n.svelte.js';

	interface Props {
		label?: string;
		tags?: string[];
		/** The vault of the item, for its looks. */
		vaultId?: string | null;
		placeholder?: string;
		disabled?: boolean;
	}

	let { label = '', tags = $bindable([]), vaultId = null, placeholder = '', disabled = false }: Props = $props();

	let text = $state('');
	let focused = $state(false);
	let active = $state(0);
	let inputEl: HTMLInputElement | undefined = $state();
	const id = `tags-${Math.random().toString(36).slice(2, 9)}`;

	let suggestions = $derived.by(() => {
		const q = text.trim().toLowerCase();
		return knownTags()
			.filter((x) => !hasTag(tags, x) && (!q || x.toLowerCase().includes(q)))
			.slice(0, 8);
	});
	let open = $derived(focused && suggestions.length > 0 && !disabled);

	function add(raw: string): void {
		const next = parseTags(raw).filter((x) => !hasTag(tags, x));
		if (next.length) tags = [...tags, ...next];
		text = '';
		active = 0;
	}

	function remove(tag: string): void {
		tags = tags.filter((x) => x !== tag);
	}

	function onkeydown(e: KeyboardEvent): void {
		if (e.key === 'ArrowDown' && open) {
			e.preventDefault();
			active = (active + 1) % suggestions.length;
		} else if (e.key === 'ArrowUp' && open) {
			e.preventDefault();
			active = (active - 1 + suggestions.length) % suggestions.length;
		} else if (e.key === 'Enter' || e.key === ',' || (e.key === 'Tab' && text.trim())) {
			const pick = open && text.trim() && suggestions[active]?.toLowerCase().startsWith(text.trim().toLowerCase()) ? suggestions[active] : text;
			if (!pick.trim()) {
				if (e.key === 'Enter' && open && suggestions[active]) {
					e.preventDefault();
					add(suggestions[active]);
				}
				return;
			}
			e.preventDefault();
			add(pick);
		} else if (e.key === 'Backspace' && !text && tags.length) {
			tags = tags.slice(0, -1);
		} else if (e.key === 'Escape' && open) {
			e.stopPropagation();
			focused = false;
		}
	}

	function onpaste(e: ClipboardEvent): void {
		const pasted = e.clipboardData?.getData('text') ?? '';
		if (pasted.includes(',')) {
			e.preventDefault();
			add(text + pasted);
		}
	}
</script>

<div class="tag-input" class:disabled class:focused>
	{#if label}<label class="label" for={id}>{label}</label>{/if}
	<div class="box" role="presentation" onclick={() => inputEl?.focus()}>
		{#each tags as tag (tag)}
			{@const m = tagMarkers([tag], vaultId)[0]}
			<span class="chip">
				{#if m}<TagMarker shape={m.shape} color={m.color} size={8} />{/if}
				<span class="chip-name">{tag}</span>
				<button type="button" class="chip-x" aria-label={t('tags.remove_one', { tag })} {disabled} onclick={(e) => { e.stopPropagation(); remove(tag); }}>×</button>
			</span>
		{/each}
		<input
			{id}
			bind:this={inputEl}
			bind:value={text}
			{disabled}
			placeholder={tags.length ? '' : placeholder}
			autocomplete="off"
			spellcheck="false"
			autocapitalize="off"
			onfocus={() => (focused = true)}
			onblur={() => {
				// After a click on a suggestion has had its turn.
				setTimeout(() => {
					focused = false;
					if (text.trim()) add(text);
				}, 120);
			}}
			oninput={() => (active = 0)}
			{onkeydown}
			{onpaste}
		/>
	</div>
	{#if open}
		<ul class="suggestions" role="listbox">
			{#each suggestions as s, i (s)}
				{@const st = tagMarkers([s], vaultId)[0]}
				<li role="option" aria-selected={i === active}>
					<button type="button" class:active={i === active} onmousedown={(e) => { e.preventDefault(); add(s); }}>
						<span class="mark">{#if st}<TagMarker shape={st.shape} color={st.color} size={8} />{/if}</span>
						{s}
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</div>

<style>
	.tag-input {
		position: relative;
		width: 100%;
	}

	.tag-input.disabled {
		opacity: 0.4;
		pointer-events: none;
	}

	.label {
		display: block;
		margin: 0 0 4px 2px;
		font-size: 0.6875rem;
		color: var(--color-text-secondary);
	}

	.focused .label {
		color: var(--color-accent);
	}

	.box {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
		min-height: 40px;
		padding: 6px 8px;
		box-sizing: border-box;
		background-color: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		cursor: text;
	}

	.focused .box {
		border-color: var(--color-accent);
	}

	.chip {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		max-width: 100%;
		padding: 1px 2px 1px 7px;
		border-radius: 999px;
		border: 1px solid var(--color-border-strong);
		font-size: var(--text-xs);
		color: var(--color-text-primary);
	}

	.chip-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.chip-x {
		border: none;
		background: transparent;
		color: var(--color-text-secondary);
		cursor: pointer;
		padding: 0 4px;
		font-size: 0.875rem;
		line-height: 1;
	}

	.chip-x:hover {
		color: var(--color-text-primary);
	}

	input {
		flex: 1 1 80px;
		min-width: 80px;
		border: none;
		outline: none;
		background: transparent;
		color: var(--color-text-primary);
		font-family: var(--font-sans);
		font-size: 0.875rem;
		padding: 4px 2px;
	}

	.suggestions {
		position: absolute;
		z-index: 30;
		left: 0;
		right: 0;
		margin: 2px 0 0;
		padding: 4px;
		list-style: none;
		background: var(--color-bg-elevated);
		border: 1px solid var(--color-border-strong);
		border-radius: var(--radius-btn);
		box-shadow: var(--shadow-lg, 0 8px 24px rgba(0, 0, 0, 0.3));
		max-height: 220px;
		overflow-y: auto;
	}

	.suggestions button {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 5px 8px;
		border: none;
		border-radius: 4px;
		background: transparent;
		color: var(--color-text-primary);
		font-size: var(--text-xs);
		text-align: left;
		cursor: pointer;
	}

	.suggestions button.active,
	.suggestions button:hover {
		background: var(--color-surface-hover);
	}

	.mark {
		display: inline-flex;
		width: 8px;
	}
</style>
