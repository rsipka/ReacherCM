// Installing the web app (its manifest and service worker come from the
// build, see web/vite.config.ts). Chromium browsers offer an install prompt
// the page can open from its own button; Safari on iPhone and iPad has none,
// so there the button shows how to add it to the Home Screen.

interface InstallPrompt extends Event {
	prompt(): Promise<void>;
	userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>;
}

/** Whether the page runs as the installed app (its own window). */
function standalone(): boolean {
	return matchMedia('(display-mode: standalone)').matches || (navigator as { standalone?: boolean }).standalone === true;
}

/** Safari on iPhone or iPad (iPadOS says it is a Mac, with touch). */
function appleMobile(): boolean {
	const ua = navigator.userAgent;
	return /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
}

let deferred: InstallPrompt | null = null;

export const install = $state({
	/** An install button makes sense: the browser offered it, or this is iOS. */
	available: false,
	/** The button can only show the Home Screen steps (iOS). */
	manual: false
});

/** Register the service worker and listen for the browser's install offer. */
export function setupInstall(): void {
	if ('serviceWorker' in navigator && import.meta.env.PROD) {
		const base = import.meta.env.BASE_URL;
		void navigator.serviceWorker.register(`${base}sw.js`, { scope: base, updateViaCache: 'none' }).catch(() => {
			/* no offline copy; the app works as before */
		});
	}
	if (standalone()) return;
	if (appleMobile()) {
		install.available = true;
		install.manual = true;
	}
	addEventListener('beforeinstallprompt', (event) => {
		event.preventDefault();
		deferred = event as InstallPrompt;
		install.available = true;
		install.manual = false;
	});
	addEventListener('appinstalled', () => {
		deferred = null;
		install.available = false;
	});
}

/** Open the browser's install prompt. False: show the manual steps instead. */
export async function promptInstall(): Promise<boolean> {
	if (!deferred) return false;
	const offer = deferred;
	deferred = null;
	// A prompt is used once; the browser offers a new one if it may.
	install.available = false;
	await offer.prompt();
	await offer.userChoice;
	return true;
}
