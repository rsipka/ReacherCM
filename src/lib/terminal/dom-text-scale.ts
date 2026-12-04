/**
 * Text the terminal draws as HTML, at the terminal's own size.
 *
 * xterm draws the screen on a canvas and measures its cells there, but the
 * word a phone keyboard is still composing (Samsung's composes every word
 * until a space) is shown in an HTML box over the cursor, the
 * "composition view". Android's WebView enlarges HTML text by the phone's
 * font size (textZoom, see MainActivity.kt), and canvas text not at all, so
 * the word being typed was larger than the screen around it and shrank back
 * when a space committed it. `text-size-adjust` does not stop that.
 *
 * The enlargement is measured, not assumed: the same text is measured in an
 * HTML box and on a canvas, and HTML text is then sized down by the
 * difference. Where they match (desktop, iOS, phone font size 100%), the
 * scale is 1 and nothing is changed.
 */

const PROBE_PX = 100;
const PROBE_TEXT = '0000000000';

/** How much larger HTML text is drawn than canvas text inside `host`. */
export function domTextScale(host: HTMLElement, fontFamily: string): number {
	const canvas = document.createElement('canvas');
	const ctx = canvas.getContext('2d');
	if (!ctx) return 1;
	const font = `${PROBE_PX}px ${fontFamily}`;
	ctx.font = font;
	const onCanvas = ctx.measureText(PROBE_TEXT).width;

	const probe = document.createElement('span');
	probe.textContent = PROBE_TEXT;
	probe.style.cssText =
		'position:absolute;left:-9999px;top:0;visibility:hidden;white-space:pre;letter-spacing:0;';
	probe.style.font = font;
	host.appendChild(probe);
	const inHtml = probe.getBoundingClientRect().width;
	probe.remove();

	if (!onCanvas || !inHtml) return 1;
	const scale = inHtml / onCanvas;
	// Rounding between the two ways of measuring is not an enlargement.
	return Math.abs(scale - 1) < 0.03 ? 1 : scale;
}

/** A font size in px for HTML text that should look `px` large. */
export function htmlFontPx(px: number, scale: number): string {
	return `${Math.round((px / scale) * 100) / 100}px`;
}

/**
 * Keep xterm's composition view at the terminal's size: xterm sets its
 * font size inline every time it moves it, so it is set again after.
 * Returns the function that stops watching.
 */
export function fixCompositionView(
	root: HTMLElement,
	scale: () => number,
	fontSize: () => number
): () => void {
	const view = root.querySelector<HTMLElement>('.composition-view');
	if (!view) return () => {};
	const apply = (): void => {
		const s = scale();
		if (s === 1) return;
		const want = htmlFontPx(fontSize(), s);
		if (view.style.fontSize !== want) view.style.fontSize = want;
	};
	const observer = new MutationObserver(apply);
	observer.observe(view, { attributes: true, attributeFilter: ['style', 'class'] });
	apply();
	return () => observer.disconnect();
}
