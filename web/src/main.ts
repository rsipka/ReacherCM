import { mount } from 'svelte';
import './style.css';
import App from './App.svelte';
import { LANGUAGES } from '../../src/lib/i18n/languages';
import { loadLocale } from '../../src/lib/i18n';
import { followViewport } from './lib/viewport';
import { setupInstall } from './lib/install.svelte';

/** The browser's first language that Reacher CM ships, else English. */
function language(): string {
	const shipped = new Set(LANGUAGES.map((l) => l.code));
	for (const tag of navigator.languages ?? [navigator.language]) {
		const code = tag.toLowerCase().split('-')[0];
		if (shipped.has(code)) return code;
	}
	return 'en';
}

const locale = language();
// The i18n module starts loading English on import; let that finish first,
// or it can land after the chosen language and replace it.
await loadLocale('en');
if (locale !== 'en') await loadLocale(locale).catch(() => loadLocale('en'));
document.documentElement.lang = locale;
followViewport();
setupInstall();
mount(App, { target: document.getElementById('app')! });

// The app is on the page: the loading splash (index.html) goes, unless
// splash.ts saw a part fail to load (a missing style sheet leaves the app
// unusable), then its error with Reload stays.
const splash = document.getElementById('splash');
if (splash && !splash.classList.contains('failed')) {
	splash.classList.add('gone');
	setTimeout(() => splash.remove(), 250);
}
