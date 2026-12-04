/** Helpers for the Trash dialog. */

const DAY_MS = 24 * 60 * 60 * 1000;

/** Days until a trashed session goes for good, counting a part day as one. */
export function trashDaysLeft(purgeAt: number, now: number): number {
	return Math.max(0, Math.ceil((purgeAt - now) / DAY_MS));
}

/**
 * The folder a Restore offers first: the one the session was in, when its
 * vault still has it; otherwise '' (no folder).
 */
export function restoreChoice(folderId: string | null | undefined, folders: { id: string }[]): string {
	return folderId && folders.some((f) => f.id === folderId) ? folderId : '';
}
