<!--
  The saved sessions as the <option>s of a <select> ("connect through",
  "reach it through", a jump host): sorted and grouped by folder as the
  session list shows them, each with its login, host and tags for the list's
  search (#lib/utils/selectMenu) to find. Goes inside the select, after any
  options of its own:

    <select bind:value={via}>
      <option value="">Directly</option>
      <SessionOptions sessions={sshSessions} />
    </select>
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { sessionListFolders, type Folder, type SessionConfig } from '#lib/ipc/sessions.js';
	import { pickerGroups } from '#lib/sessions/folder-tree.js';
	import { t } from '#lib/state/i18n.svelte.js';

	interface Props {
		sessions: SessionConfig[];
		/** Put before each session's id in its option's value ("s:"). */
		prefix?: string;
		/** The heading over the sessions when none is in a folder; none by default. */
		heading?: string;
		/** An option's text; by default "name (user@host)". */
		label?: (s: SessionConfig) => string;
		/** The folders, when the page has them; otherwise they are read here. */
		folders?: Folder[];
	}

	let { sessions, prefix = '', heading, label = defaultLabel, folders }: Props = $props();

	let loaded = $state<Folder[]>([]);
	onMount(() => {
		if (folders) return;
		sessionListFolders()
			.then((f) => (loaded = f))
			.catch(() => {
				// Not grouped, still sorted by name.
			});
	});

	let groups = $derived(pickerGroups(sessions, folders ?? loaded));
	let inFolders = $derived(groups.some((g) => g.folderId !== null));

	function defaultLabel(s: SessionConfig): string {
		if (!s.host) return s.name;
		return `${s.name} (${s.username ? `${s.username}@` : ''}${s.host})`;
	}

	/** What the search finds a session by, beside its label and folder. */
	function searchText(s: SessionConfig): string {
		return [s.username, s.host, ...(s.alt_addresses ?? []).flatMap((a) => [a.host, a.label ?? '']), ...s.tags].filter(Boolean).join(' ');
	}
</script>

{#snippet option(s: SessionConfig)}
	<option value={prefix + s.id} data-search={searchText(s)}>{label(s)}</option>
{/snippet}

{#each groups as g (g.folderId ?? '')}
	{#if inFolders || heading}
		<optgroup label={g.label ?? (inFolders ? t('session.no_folder') : heading)}>
			{#each g.sessions as s (s.id)}{@render option(s)}{/each}
		</optgroup>
	{:else}
		{#each g.sessions as s (s.id)}{@render option(s)}{/each}
	{/if}
{/each}
