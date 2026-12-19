import { writable, readonly } from 'svelte/store';

// This preference belongs to the local SSH agent, never a synced credential.
const preference = 'ssh.immurok.autoDetect';
let memoryOverride: boolean | undefined;
function read(): boolean {
	if (memoryOverride !== undefined) return memoryOverride;
	try {
		return localStorage.getItem(preference) !== 'off';
	} catch {
		return true;
	}
}

const automatic = writable(true, (set) => {
	set(read());
	if (typeof window === 'undefined') return;
	function update(event: StorageEvent) {
		if (event.key === preference || event.key === null) set(read());
	}
	window.addEventListener('storage', update);
	return () => window.removeEventListener('storage', update);
});
export const autoDetect = readonly(automatic);

export function setAutoDetect(enabled: boolean) {
	try {
		localStorage.setItem(preference, enabled ? 'on' : 'off');
		memoryOverride = undefined;
	} catch {
		memoryOverride = enabled;
	}
	automatic.set(enabled);
}
