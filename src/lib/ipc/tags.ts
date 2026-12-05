import { invoke } from '@tauri-apps/api/core';
import type { TagStyle, VaultTagStyles } from '#lib/sessions/tags.js';

/** Every vault's tag looks: the user's own (vaultId null), then each shared
 *  or user vault that has any. */
export function tagStylesList(): Promise<VaultTagStyles[]> {
	return invoke<VaultTagStyles[]>('tag_styles_list');
}

/** Replace one vault's tag looks (null: the user's own). */
export function tagStylesSave(vaultId: string | null, styles: TagStyle[]): Promise<TagStyle[]> {
	return invoke<TagStyle[]>('tag_styles_save', { vaultId, styles });
}
