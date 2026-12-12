/**
 * The named colours a folder icon or a tab can take. Stored by name, so a
 * stored value stays short, syncs as plain text, and the colours can be
 * tuned here without touching anyone's data. No imports, so the node test
 * scripts can load it.
 */

export interface FolderColor {
	key: string;
	/** Bright enough on a dark sidebar, deep enough on a light one. */
	hex: string;
}

export const folderColors: FolderColor[] = [
	{ key: 'red', hex: '#ef4444' },
	{ key: 'orange', hex: '#f97316' },
	{ key: 'amber', hex: '#f59e0b' },
	{ key: 'yellow', hex: '#d4b106' },
	{ key: 'lime', hex: '#65a30d' },
	{ key: 'green', hex: '#22c55e' },
	{ key: 'teal', hex: '#14b8a6' },
	{ key: 'cyan', hex: '#06b6d4' },
	{ key: 'blue', hex: '#3b82f6' },
	{ key: 'indigo', hex: '#6366f1' },
	{ key: 'purple', hex: '#a855f7' },
	{ key: 'pink', hex: '#ec4899' },
	{ key: 'brown', hex: '#a16207' },
	{ key: 'grey', hex: '#94a3b8' }
];

const colorsByKey = new Map(folderColors.map((c) => [c.key, c.hex]));

/** A colour name as CSS, or undefined for none or one this version does not know. */
export function folderColorCss(color: string | null | undefined): string | undefined {
	return color ? colorsByKey.get(color) : undefined;
}
