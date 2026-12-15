// The part of the screen the page really has on phones and tablets.
//
// Android (with interactive-widget=resizes-content, see index.html) shrinks
// the page for the on-screen keyboard by itself. iOS does not: the keyboard
// covers the bottom of the page and Safari pans it out of the way. So on
// touch screens the page follows the visual viewport: --vv-height and
// --vv-top size and place the open app (App.svelte), terminals refit to the
// room left above the keyboard, and the key row stays on top of it.
// html.keyboard says an on-screen keyboard is open (style.css drops the home
// bar's inset then).

/** Smaller than the window by this much: a keyboard, not browser bars. */
const KEYBOARD_MIN_PX = 120;

export function followViewport(): void {
	const vv = window.visualViewport;
	if (!vv || !matchMedia('(pointer: coarse)').matches) return;
	const root = document.documentElement;
	let frame = 0;
	// The tallest the page has been in this orientation: Android shrinks the
	// window itself for a keyboard, so the window alone can't tell.
	let tallest = 0;
	const update = () => {
		frame = 0;
		// Zoomed in by a pinch: the app keeps its size and the person pans.
		if (vv.scale > 1.01) return;
		root.style.setProperty('--vv-height', `${Math.round(vv.height)}px`);
		root.style.setProperty('--vv-top', `${Math.round(vv.offsetTop)}px`);
		tallest = Math.max(tallest, innerHeight, vv.height);
		root.classList.toggle('keyboard', tallest - vv.height > KEYBOARD_MIN_PX);
	};
	const schedule = () => {
		if (!frame) frame = requestAnimationFrame(update);
	};
	vv.addEventListener('resize', schedule);
	vv.addEventListener('scroll', schedule);
	addEventListener('orientationchange', () => {
		tallest = 0;
		schedule();
	});
	update();
}
