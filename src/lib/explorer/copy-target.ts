/**
 * The target typed in the F5 Copy and F6 Move dialogs of the full-pane file
 * manager, read as Total Commander reads it: a path is on the other side
 * (relative to the folder open there), and a bare name with no separator
 * stays in the source folder, so F6 with a new name renames in place.
 *
 * No Svelte or IPC here, so `npm run copy-target:test` runs it in Node.
 */

export type Side = 'local' | 'remote';

/** The separator a side's paths use: a server's is `/`; this computer's
 *  is `\` on Windows, which its paths show. */
export function separator(side: Side, sample: string): '/' | '\\' {
	if (side === 'remote') return '/';
	return sample.includes('\\') && !sample.startsWith('/') ? '\\' : '/';
}

function isSep(side: Side, ch: string): boolean {
	return ch === '/' || (side === 'local' && ch === '\\');
}

export function hasSeparator(side: Side, text: string): boolean {
	return [...text].some((ch) => isSep(side, ch));
}

function isAbsolute(side: Side, path: string): boolean {
	if (path.startsWith('/')) return true;
	return side === 'local' && (path.startsWith('\\') || /^[A-Za-z]:[\\/]/.test(path));
}

/** `name` in `dir`, with the side's separator. */
export function joinPath(side: Side, dir: string, name: string): string {
	const sep = separator(side, dir);
	return dir.length > 0 && isSep(side, dir[dir.length - 1]) ? dir + name : `${dir}${sep}${name}`;
}

/** A folder path that ends in its separator, as the dialog shows a folder. */
export function asFolder(side: Side, dir: string): string {
	return dir.length > 0 && isSep(side, dir[dir.length - 1]) ? dir : dir + separator(side, dir);
}

/** Without a trailing separator, but a root (`/`, `C:\`) stays whole. */
function trimFolder(side: Side, dir: string): string {
	let out = dir;
	while (out.length > 1 && isSep(side, out[out.length - 1]) && !/^[A-Za-z]:[\\/]$/.test(out)) out = out.slice(0, -1);
	return out;
}

export type CopyTarget =
	/** A name alone: in the source's own folder. */
	| { kind: 'here'; name: string }
	/** On the other side: into `dir`, under `name` when one was given. */
	| { kind: 'there'; dir: string; name?: string };

/**
 * Read the dialog's text. `otherDir` is the folder open on the other side,
 * which a relative path starts from. Undefined for nothing typed, or for a
 * path that ends in `..`/`.` (not a name to give a copy).
 */
export function parseTarget(side: Side, otherDir: string, text: string): CopyTarget | undefined {
	const typed = text.trim();
	if (!typed) return undefined;
	if (!hasSeparator(side, typed)) {
		if (typed === '.' || typed === '..') return undefined;
		return { kind: 'here', name: typed };
	}
	const full = isAbsolute(side, typed) ? typed : joinPath(side, otherDir, typed);
	if (isSep(side, full[full.length - 1])) return { kind: 'there', dir: trimFolder(side, full) };
	let cut = full.length - 1;
	while (cut >= 0 && !isSep(side, full[cut])) cut--;
	const name = full.slice(cut + 1);
	if (name === '.' || name === '..') return undefined;
	// `/x` → `/`, `C:\x` → `C:\`.
	let dir = full.slice(0, cut);
	if (dir === '' || /^[A-Za-z]:$/.test(dir)) dir = full.slice(0, cut + 1);
	return { kind: 'there', dir: trimFolder(side, dir), name };
}

/** The part of a single item's target to select when the dialog opens:
 *  its name without the extension, as file managers do for a rename. */
export function nameSelection(value: string, isDirectory: boolean): [number, number] {
	let start = value.length;
	while (start > 0 && value[start - 1] !== '/' && value[start - 1] !== '\\') start--;
	const name = value.slice(start);
	const dot = isDirectory ? -1 : name.lastIndexOf('.');
	return [start, dot > 0 ? start + dot : value.length];
}
