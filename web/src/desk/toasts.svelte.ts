// `#lib/state/toasts.svelte.js` in the web app: short notes at the bottom
// of the page (see Toasts.svelte).
export type ToastType = 'info' | 'success' | 'warning' | 'error';

export interface Toast {
	id: number;
	message: string;
	type: ToastType;
}

export const toasts = $state<Toast[]>([]);
let next = 1;

export function addToast(message: string, type: ToastType = 'info', duration = 3000): Toast {
	const toast = { id: next++, message, type };
	toasts.push(toast);
	// Errors stay a little longer: they are read, not glanced at.
	setTimeout(() => removeToast(toast.id), type === 'error' ? Math.max(duration, 6000) : duration);
	return toast;
}

export function removeToast(id: number): void {
	const at = toasts.findIndex((t) => t.id === id);
	if (at >= 0) toasts.splice(at, 1);
}
