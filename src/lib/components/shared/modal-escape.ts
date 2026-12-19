// One listener decides once per keypress, even if closing a dialog immediately
// removes it or its close guard refuses to dismiss it.
type Layer = { zIndex: number; close: () => void };
const layers = new Map<HTMLElement, Layer>();

function onKeydown(event: KeyboardEvent) {
	if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;

	// Each backdrop creates a stacking context. Pick the frontmost sibling
	// at each depth, so a nested modal cannot outrank a higher root overlay.
	const front = new Map<HTMLElement | null, HTMLElement>();
	for (const [el, layer] of layers) {
		if (!el.isConnected) continue;
		let parent = el.parentElement;
		while (parent && !layers.has(parent)) parent = parent.parentElement;
		const prev = front.get(parent);
		const z = prev ? layers.get(prev)!.zIndex : -Infinity;
		if (!prev || layer.zIndex > z ||
			(layer.zIndex === z && (prev.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING))) {
			front.set(parent, el);
		}
	}
	let top = front.get(null);
	if (!top) return;
	while (front.has(top)) top = front.get(top)!;
	event.preventDefault();
	event.stopPropagation();
	if (!event.repeat) layers.get(top)!.close();
}

export function registerModal(el: HTMLElement, zIndex: number, close: () => void) {
	if (!layers.size) document.addEventListener('keydown', onKeydown);
	layers.set(el, { zIndex, close });
	return () => {
		layers.delete(el);
		if (!layers.size) document.removeEventListener('keydown', onKeydown);
	};
}
