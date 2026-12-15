// Watches the loading splash in index.html until main.ts takes it away.
// It imports nothing, so it loads even when the app's own scripts do not:
// a script or style that fails to download, or an error while the app
// starts, turns the bar into a message with Reload; a slow start gets a
// hint after a while. The app's translations are not loaded yet, so the
// few words here are English, or Czech for a Czech browser.

const splash = document.getElementById('splash');
const note = splash?.querySelector<HTMLElement>('.note');
const button = splash?.querySelector<HTMLButtonElement>('button');

const czech = (navigator.language ?? '').toLowerCase().startsWith('cs');
const text = czech
	? {
			slow: 'Načítání trvá déle než obvykle.',
			failed: 'Reacher CM se nepodařilo načíst. Zkontrolujte připojení a zkuste to znovu.',
			reload: 'Načíst znovu'
		}
	: {
			slow: 'Loading is taking longer than usual.',
			failed: 'Reacher CM could not load. Check your connection and try again.',
			reload: 'Reload'
		};

/** True while the splash is still up (main.ts marks it gone once mounted). */
function waiting(): boolean {
	return !!splash && splash.isConnected && !splash.classList.contains('gone');
}

function show(state: 'slow' | 'failed'): void {
	if (!splash || !note || !waiting() || splash.classList.contains('failed')) return;
	splash.classList.remove('slow');
	splash.classList.add(state);
	note.textContent = text[state];
	splash.setAttribute('role', state === 'failed' ? 'alert' : 'status');
}

if (splash && note && button) {
	button.textContent = text.reload;
	button.addEventListener('click', () => location.reload());

	// A script, module part or style sheet that does not arrive fires
	// `error` on its element (not bubbling, so listen in the capture phase);
	// an exception while main.ts starts reaches the window as `error` too,
	// a rejected promise as `unhandledrejection`.
	const failed = (event: Event) => {
		const el = event.target;
		const resource =
			el instanceof HTMLScriptElement ||
			(el instanceof HTMLLinkElement && /stylesheet|modulepreload/.test(el.rel));
		if (resource || el === window || event instanceof ErrorEvent) show('failed');
	};
	window.addEventListener('error', failed, true);
	window.addEventListener('unhandledrejection', () => show('failed'));

	setTimeout(() => show('slow'), 20_000);
}
