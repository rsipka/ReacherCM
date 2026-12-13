import { openSettings } from '#lib/state/shortcuts.svelte.js';

/**
 * A vault access request the person chose to review from its notice. The
 * Device approvals list picks it up and shows its code straight away.
 */
export const vaultReview = $state<{ id: string | null; label: string }>({ id: null, label: '' });

export function reviewVaultRequest(id: string, label = ''): void {
	vaultReview.label = label;
	vaultReview.id = id;
	openSettings('sync_account.device_approvals');
}
