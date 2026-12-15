// Watches the loading splash in index.html until main.ts takes it away.
// It imports nothing, so it loads even when the app's own scripts do not:
// a script or style that fails to download, or an error while the app
// starts, shows the splash's note and Reload link at once with an error
// (they appear after 20 s anyway, by CSS, even without this script). The
// app's translations are not loaded yet, so the words here are English, or
// Czech for a Czech browser.

const splash = document.getElementById('splash');
const note = splash?.querySelector<HTMLElement>('.note');
const reload = splash?.querySelector<HTMLElement>('.reload');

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

function fail(): void {
	if (!splash || !note || !waiting() || splash.classList.contains('failed')) return;
	splash.classList.add('failed');
	note.textContent = text.failed;
	splash.setAttribute('role', 'alert');
}

if (splash && note && reload) {
	note.textContent = text.slow;
	reload.textContent = text.reload;

	// A script, module part or style sheet that does not arrive fires
	// `error` on its element (not bubbling, so listen in the capture phase);
	// an exception while main.ts starts reaches the window as `error` too,
	// a rejected promise as `unhandledrejection`.
	window.addEventListener(
		'error',
		(event) => {
			const el = event.target;
			const resource =
				el instanceof HTMLScriptElement ||
				(el instanceof HTMLLinkElement && /stylesheet|modulepreload/.test(el.rel));
			if (resource || el === window || event instanceof ErrorEvent) fail();
		},
		true
	);
	window.addEventListener('unhandledrejection', fail);
}
