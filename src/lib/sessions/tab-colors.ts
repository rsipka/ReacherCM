/**
 * The colour of a session's tabs: the session's own tab colour, else the
 * nearest folder above that says one, else (as Settings > Appearance > Tab
 * colours allows) the nearest coloured folder icon, then the first tag
 * marker with a colour. `none` on the session or a folder stops the walk:
 * no colour there, whatever is further up.
 *
 * Colours are stored by name (the folder icon palette), so they sync as
 * short text and stay readable when the palette is tuned.
 */
import { folderColorCss } from '../data/palette.ts';

export type TabColorSource = 'off' | 'set' | 'folder-icons' | 'tags';

/** Stored on a session or folder to say "no tab colour", even where a
 *  folder above gives one. */
export const NO_TAB_COLOR = 'none';

export interface TabColorSession {
	tab_color?: string | null;
	folder_id?: string | null;
	tags?: readonly string[] | null;
}

export interface TabColorFolder {
	id: string;
	parent_id?: string | null;
	tab_color?: string | null;
	/** The folder icon's colour. */
	color?: string | null;
}

/** Where a colour came from, for the editor's "inherited" hint. */
export interface ResolvedTabColor {
	css: string;
	name: string;
	from: 'session' | 'folder' | 'folder-icon' | 'tag';
	/** The folder it came from, or the tag. */
	by?: string;
}

/** The colour a session's tabs take, or null for none. `tagColor` gives the
 *  CSS colour of the first coloured tag marker of a list of tags. */
export function resolveTabColor(
	session: TabColorSession,
	folders: ReadonlyMap<string, TabColorFolder>,
	source: TabColorSource,
	tagColor?: (tags: readonly string[]) => { css: string; tag: string } | null,
): ResolvedTabColor | null {
	if (source === 'off') return null;
	const own = session.tab_color;
	if (own === NO_TAB_COLOR) return null;
	const ownCss = folderColorCss(own);
	if (own && ownCss) return { css: ownCss, name: own, from: 'session' };
	return inheritedTabColor(session.folder_id ?? null, folders, source, session.tags ?? [], tagColor);
}

/** What a session in `folderId` would take with no colour of its own. */
export function inheritedTabColor(
	folderId: string | null,
	folders: ReadonlyMap<string, TabColorFolder>,
	source: TabColorSource,
	tags: readonly string[] = [],
	tagColor?: (tags: readonly string[]) => { css: string; tag: string } | null,
): ResolvedTabColor | null {
	if (source === 'off') return null;
	const seen = new Set<string>();
	let id = folderId;
	while (id && !seen.has(id)) {
		seen.add(id);
		const f = folders.get(id);
		if (!f) break;
		if (f.tab_color === NO_TAB_COLOR) return null;
		const css = folderColorCss(f.tab_color);
		if (f.tab_color && css) return { css, name: f.tab_color, from: 'folder', by: f.id };
		if (source !== 'set') {
			const icon = folderColorCss(f.color);
			if (f.color && icon) return { css: icon, name: f.color, from: 'folder-icon', by: f.id };
		}
		id = f.parent_id ?? null;
	}
	if (source === 'tags' && tags.length && tagColor) {
		const t = tagColor(tags);
		if (t) return { css: t.css, name: t.tag, from: 'tag', by: t.tag };
	}
	return null;
}
