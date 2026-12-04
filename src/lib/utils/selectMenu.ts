/**
 * Draws the open list of every native <select> in the page, in the theme.
 *
 * A native select's popup belongs to the platform, not the page. On Linux,
 * WebKitGTK draws it as a GTK menu that ignores every style on <option>, so
 * under a dark KDE/GTK theme it could come out white with the theme's white
 * text on it (#110), and on Windows and macOS it is the system's grey, not
 * the theme. CSS cannot reach it on any of them.
 *
 * So the popup is replaced, not the select: the <select> stays in the page as
 * the field people focus and tab to, keeping its own styling, its label and
 * every `bind:value` and `onchange` on it; only opening it shows this list
 * instead. Picking an option sets the select's value and fires the same
 * `input` and `change` events a native pick does.
 *
 * Focus stays on the select while the list is open (the list is pointed to by
 * aria-activedescendant), so dialogs that keep focus inside themselves never
 * fight it.
 *
 * A long list (SEARCH_MIN options or more, or a select marked `data-search`)
 * gets a search field on top. Typing there keeps the rows whose label, group
 * heading or `data-search` text holds every word typed; on a desktop the
 * field takes the keyboard as the list opens. `data-search="off"` leaves a
 * list without one.
 */

import { safeInsets } from '#lib/edges.js';
import { isIos } from '#lib/platform.js';

/** One row of the list: an option, or the heading of an <optgroup>. */
export interface MenuRow {
	label: string;
	/** Index into select.options; -1 for a group heading. */
	index: number;
	disabled: boolean;
	group: boolean;
	/** An option inside an <optgroup>, drawn indented under its heading. */
	inGroup: boolean;
	/** What a search looks in, lower case: the label, its group's heading and
	 *  the option's `data-search` text (a host, tags, a folder). */
	text?: string;
}

/** Lists with at least this many options to pick get a search field. */
export const SEARCH_MIN = 10;

/** The rows a select shows, in order. Hidden options are left out. */
export function menuRows(select: HTMLSelectElement): MenuRow[] {
	const rows: MenuRow[] = [];
	const options = Array.from(select.options);
	const add = (o: HTMLOptionElement, inGroup: boolean, groupDisabled: boolean, heading = '') => {
		if (o.hidden) return;
		const label = o.label || o.text;
		rows.push({
			label,
			index: options.indexOf(o),
			disabled: o.disabled || groupDisabled,
			group: false,
			inGroup,
			text: [label, heading, o.dataset.search ?? ''].join(' ').toLocaleLowerCase()
		});
	};
	for (const child of Array.from(select.children)) {
		if (child instanceof HTMLOptGroupElement) {
			if (child.hidden) continue;
			rows.push({ label: child.label, index: -1, disabled: true, group: true, inGroup: false });
			for (const o of Array.from(child.children)) {
				if (o instanceof HTMLOptionElement) add(o, true, child.disabled, child.label);
			}
		} else if (child instanceof HTMLOptionElement) {
			add(child, false, false);
		}
	}
	return rows;
}

/**
 * Whether a select's list gets a search field: `data-search` (the attribute's
 * value, null when it has none) turns it on, `data-search="off"` off, and
 * otherwise a list of SEARCH_MIN options or more has one.
 */
export function wantsSearch(attr: string | null, rows: MenuRow[]): boolean {
	if (attr === 'off' || attr === 'false') return false;
	if (attr !== null) return true;
	return rows.filter((r) => !r.group && !r.disabled).length >= SEARCH_MIN;
}

/**
 * The rows that match `query`: options whose text holds every word of it, in
 * any order and case, under their group's heading. Disabled options (a
 * "choose one" prompt, a missing entry) are left out once something is typed.
 */
export function filterRows(rows: MenuRow[], query: string): MenuRow[] {
	const words = query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
	if (words.length === 0) return rows;
	const out: MenuRow[] = [];
	let heading: MenuRow | null = null;
	for (const r of rows) {
		if (r.group) {
			heading = r;
			continue;
		}
		if (!r.inGroup) heading = null;
		if (r.disabled) continue;
		const text = r.text ?? r.label.toLocaleLowerCase();
		if (!words.every((w) => text.includes(w))) continue;
		if (heading) {
			out.push(heading);
			heading = null;
		}
		out.push(r);
	}
	return out;
}

/** The next row that can be picked from `from`, going `step` (±1), or `from` if none. */
export function stepRow(rows: MenuRow[], from: number, step: number): number {
	for (let i = from + step; i >= 0 && i < rows.length; i += step) {
		if (!rows[i].disabled) return i;
	}
	return from;
}

/**
 * The row type-to-find lands on for `typed`. Typing the same letter again
 * moves to the next row starting with it, as native lists do.
 */
export function findRow(rows: MenuRow[], typed: string, from: number): number {
	const q = typed.toLocaleLowerCase();
	const repeat = q.length > 1 && [...q].every((c) => c === q[0]);
	const needle = repeat ? q[0] : q;
	const start = needle.length === 1 ? from + 1 : from;
	for (let k = 0; k < rows.length; k++) {
		const i = (start + k) % rows.length;
		const r = rows[i];
		if (!r.disabled && r.label.trim().toLocaleLowerCase().startsWith(needle)) return i;
	}
	return -1;
}

/** The select this event is about, when it is one whose popup we draw. */
function selectOf(target: EventTarget | null): HTMLSelectElement | null {
	if (!(target instanceof Element)) return null;
	const el = target.closest('select');
	if (!el || el.disabled || el.multiple || el.size > 1) return null;
	return el;
}

const GAP = 4;
const MARGIN = 8;
const MAX_HEIGHT = 320;
/** How far a finger may move and still count as a tap, not a scroll. */
const TAP_SLOP = 10;

let ids = 0;

/** The words a searchable list shows, in the app's language. */
export interface SelectMenuText {
	search: () => string;
	noMatches: () => string;
}

/** Starts drawing select popups in the page. Returns the way to stop. */
export function installSelectMenus(text: SelectMenuText = { search: () => 'Search', noMatches: () => 'No matches' }): () => void {
	let select: HTMLSelectElement | null = null;
	/** Every row of the open select; `rows` is those the search left. */
	let allRows: MenuRow[] = [];
	let rows: MenuRow[] = [];
	let active = -1;
	let menu: HTMLDivElement | null = null;
	/** The element the rows are drawn in: the menu, or its list under a search. */
	let list: HTMLDivElement | null = null;
	let search: HTMLInputElement | null = null;
	/** The height the menu opened at, so a search does not move it about. */
	let natural = 0;
	let typed = '';
	let typedAt = 0;

	function pick(row: number) {
		const s = select;
		const r = rows[row];
		close();
		if (!s || !r || r.disabled) return;
		if (s.selectedIndex !== r.index) {
			s.selectedIndex = r.index;
			s.dispatchEvent(new Event('input', { bubbles: true }));
			s.dispatchEvent(new Event('change', { bubbles: true }));
		}
	}

	function setActive(row: number) {
		if (!list) return;
		list.querySelector('.select-menu-row.active')?.classList.remove('active');
		active = row;
		const el = rows[row] ? (list.children[row] as HTMLElement | undefined) : undefined;
		if (!el) {
			select?.removeAttribute('aria-activedescendant');
			search?.removeAttribute('aria-activedescendant');
			return;
		}
		el.classList.add('active');
		select?.setAttribute('aria-activedescendant', el.id);
		search?.setAttribute('aria-activedescendant', el.id);
		// Keep it in view without scrolling the page behind.
		const top = el.offsetTop;
		const bottom = top + el.offsetHeight;
		if (top < list.scrollTop) list.scrollTop = top;
		else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
	}

	function place() {
		if (!menu || !select) return;
		const r = select.getBoundingClientRect();
		// The window less a phone's status bar, camera cutout and gesture bar.
		const safe = safeInsets();
		const vw = window.innerWidth - safe.right;
		const vh = window.innerHeight - safe.bottom;
		const below = vh - r.bottom - GAP - MARGIN;
		const above = r.top - safe.top - GAP - MARGIN;
		menu.style.minWidth = `${Math.round(r.width)}px`;
		menu.style.maxWidth = `${vw - safe.left - MARGIN * 2}px`;
		menu.style.maxHeight = '';
		menu.style.height = '';
		if (!search || !natural) natural = Math.min(menu.scrollHeight, MAX_HEIGHT);
		// Downward unless it would not fit there and there is more room above.
		const down = natural <= below || below >= above;
		const room = Math.max(0, Math.min(MAX_HEIGHT, down ? below : above));
		menu.style.maxHeight = `${room}px`;
		const h = Math.min(natural, room);
		// With a search the menu keeps its height while rows come and go, so
		// one that opened upwards stays against its field.
		if (search) menu.style.height = `${h}px`;
		menu.style.top = `${down ? r.bottom + GAP : r.top - GAP - h}px`;
		const w = menu.offsetWidth;
		menu.style.left = `${Math.min(Math.max(safe.left + MARGIN, r.left), Math.max(safe.left + MARGIN, vw - w - MARGIN))}px`;
	}

	/** Draws the rows the search leaves, with the chosen or first one active. */
	function draw() {
		if (!list || !select) return;
		const s = select;
		const query = search?.value.trim() ?? '';
		rows = filterRows(allRows, query);
		list.replaceChildren();
		rows.forEach((r, i) => {
			const el = document.createElement('div');
			el.id = `${list!.id}-${i}`;
			el.className = 'select-menu-row';
			el.textContent = r.label;
			if (r.group) {
				el.classList.add('group');
				el.setAttribute('role', 'presentation');
			} else {
				el.setAttribute('role', 'option');
				const chosen = r.index === s.selectedIndex;
				el.setAttribute('aria-selected', String(chosen));
				if (chosen) el.classList.add('selected');
				if (r.inGroup) el.classList.add('in-group');
				if (r.disabled) {
					el.classList.add('disabled');
					el.setAttribute('aria-disabled', 'true');
				}
			}
			list!.appendChild(el);
		});
		if (rows.length === 0) {
			const none = document.createElement('div');
			none.className = 'select-menu-empty';
			none.setAttribute('role', 'presentation');
			none.textContent = text.noMatches();
			list.appendChild(none);
		}
		list.scrollTop = 0;
		const current = query ? -1 : rows.findIndex((r) => r.index === s.selectedIndex && !r.disabled);
		setActive(current >= 0 ? current : stepRow(rows, -1, 1));
	}

	function open(s: HTMLSelectElement) {
		close();
		select = s;
		allRows = menuRows(s);
		const id = `select-menu-${++ids}`;
		menu = document.createElement('div');
		menu.className = 'select-menu';
		const name = s.getAttribute('aria-label') ?? s.labels?.[0]?.textContent?.trim();
		// Same font as the field it opened from, so a compact toolbar select
		// opens a compact list.
		const cs = getComputedStyle(s);
		menu.style.fontFamily = cs.fontFamily;
		menu.style.fontSize = cs.fontSize;

		if (wantsSearch(s.getAttribute('data-search'), allRows)) {
			menu.classList.add('searchable');
			search = document.createElement('input');
			search.type = 'search';
			search.className = 'select-menu-search';
			search.placeholder = text.search();
			search.setAttribute('aria-label', name ? `${text.search()}: ${name}` : text.search());
			search.setAttribute('aria-controls', id);
			search.setAttribute('aria-autocomplete', 'list');
			search.autocomplete = 'off';
			search.spellcheck = false;
			search.addEventListener('input', draw);
			menu.appendChild(search);
			list = document.createElement('div');
			list.className = 'select-menu-list';
			menu.appendChild(list);
		} else {
			list = menu;
		}
		list.id = id;
		list.setAttribute('role', 'listbox');
		if (name) list.setAttribute('aria-label', name);

		// Clicks on the rows keep the keyboard where it is; the search field
		// takes it, to type in.
		menu.addEventListener('mousedown', (e) => {
			if (e.target !== search) e.preventDefault();
		});
		menu.addEventListener('mousemove', (e) => {
			const row = rowOf(e.target);
			if (row >= 0 && row !== active && !rows[row].disabled) setActive(row);
		});
		menu.addEventListener('click', (e) => {
			const row = rowOf(e.target);
			if (row >= 0 && !rows[row].disabled) pick(row);
		});

		document.body.appendChild(menu);
		s.setAttribute('aria-expanded', 'true');
		s.setAttribute('aria-controls', id);
		draw();
		place();
		// Keep the chosen row in view now that the list has its height.
		if (active >= 0) setActive(active);
		// A phone would pop its keyboard over the list: there the field is
		// tapped to search.
		if (search && !coarse()) search.focus({ preventScroll: true });
	}

	function rowOf(target: EventTarget | null): number {
		if (!list || !(target instanceof Element)) return -1;
		const el = target.closest('.select-menu-row');
		return el && el.parentElement === list ? Array.prototype.indexOf.call(list.children, el) : -1;
	}

	function close() {
		const s = select;
		const searching = !!search && document.activeElement === search;
		if (s) {
			s.removeAttribute('aria-expanded');
			s.removeAttribute('aria-controls');
			s.removeAttribute('aria-activedescendant');
		}
		menu?.remove();
		menu = null;
		list = null;
		search = null;
		natural = 0;
		select = null;
		allRows = [];
		rows = [];
		active = -1;
		typed = '';
		// The keyboard goes back to the field the search took it from.
		if (searching && s?.isConnected) s.focus({ preventScroll: true });
	}

	/** Whether the main pointer is a finger. */
	function coarse(): boolean {
		return typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches;
	}

	/** Whether someone is typing in the open list's search. */
	function searching(): boolean {
		return !!search && document.activeElement === search;
	}
	/** Moves a closed select to the next or previous option, as arrow keys do. */
	function nudge(s: HTMLSelectElement, step: number) {
		const r = menuRows(s);
		const at = r.findIndex((x) => x.index === s.selectedIndex);
		const next = stepRow(r, at, step);
		if (next === at || next < 0 || r[next].disabled) return;
		s.selectedIndex = r[next].index;
		s.dispatchEvent(new Event('input', { bubbles: true }));
		s.dispatchEvent(new Event('change', { bubbles: true }));
	}

	function onMouseDown(e: MouseEvent) {
		if (menu?.contains(e.target as Node)) return;
		const s = selectOf(e.target);
		if (s && e.button === 0) {
			e.preventDefault();
			// Focusing a select on iOS opens the system picker over this list.
			if (!ios) s.focus();
			if (select === s) close();
			else open(s);
			return;
		}
		close();
	}

	// iOS opens its own picker wheel when a select is tapped or focused, and
	// a prevented mousedown does not stop it: the mouse events come after the
	// touch, too late. So on iOS the tap is taken at touchend, whose default
	// is the focus and the picker, and the select is never focused.
	const ios = isIos();
	let touchAt: { x: number; y: number } | null = null;

	function onTouchStart(e: TouchEvent) {
		const t = e.touches[0];
		touchAt = e.touches.length === 1 && t ? { x: t.clientX, y: t.clientY } : null;
	}

	function onTouchEnd(e: TouchEvent) {
		const start = touchAt;
		touchAt = null;
		if (menu?.contains(e.target as Node)) return;
		const s = selectOf(e.target);
		if (!s || !start) return;
		const t = e.changedTouches[0];
		if (!t || Math.hypot(t.clientX - start.x, t.clientY - start.y) > TAP_SLOP) return;
		e.preventDefault();
		if (select === s) close();
		else open(s);
	}

	function onKeyDown(e: KeyboardEvent) {
		if (menu && select) {
			if (e.target !== select && !menu.contains(e.target as Node)) {
				close();
				return;
			}
			const inSearch = e.target === search;
			// In the search field, keys that edit the text are its own.
			if (inSearch && (e.key.length === 1 || e.key === 'Home' || e.key === 'End')) return;
			if (search && !inSearch && e.key.length === 1 && e.key !== ' ' && !e.ctrlKey && !e.metaKey && !e.altKey) {
				// Typed on the field itself (a phone with a keyboard): search.
				e.preventDefault();
				e.stopPropagation();
				search.focus({ preventScroll: true });
				search.value += e.key;
				draw();
				return;
			}
			let handled = true;
			switch (e.key) {
				case 'ArrowDown':
					setActive(stepRow(rows, active, 1));
					break;
				case 'ArrowUp':
					if (e.altKey) pick(active);
					else setActive(stepRow(rows, active, -1));
					break;
				case 'Home':
					setActive(stepRow(rows, -1, 1));
					break;
				case 'End':
					setActive(stepRow(rows, rows.length, -1));
					break;
				case 'PageDown':
				case 'PageUp': {
					const step = e.key === 'PageDown' ? 1 : -1;
					let row = active;
					for (let i = 0; i < 10; i++) row = stepRow(rows, row, step);
					setActive(row);
					break;
				}
				case 'Enter':
					pick(active);
					break;
				case ' ':
					if (typed && Date.now() - typedAt < 600) handled = typeAhead(e.key);
					else pick(active);
					break;
				case 'Escape':
					close();
					break;
				case 'Tab':
					// Let focus move on as usual; the list just goes away. From
					// the search, the keyboard goes back to the field first.
					close();
					handled = inSearch;
					break;
				default:
					handled = e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey && typeAhead(e.key);
			}
			if (handled) {
				e.preventDefault();
				e.stopPropagation();
			}
			return;
		}

		const s = selectOf(e.target);
		if (!s || e.ctrlKey || e.metaKey) return;
		// Enter too: WebKitGTK opens its own popup on it.
		const opens =
			e.key === 'F4' ||
			e.key === ' ' ||
			e.key === 'Enter' ||
			((e.key === 'ArrowDown' || e.key === 'ArrowUp') && e.altKey);
		if (opens) {
			e.preventDefault();
			e.stopPropagation();
			open(s);
		} else if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && !e.shiftKey) {
			// Native arrows open the popup on macOS and step the value elsewhere;
			// stepping everywhere keeps one behaviour and never shows the old popup.
			e.preventDefault();
			e.stopPropagation();
			nudge(s, e.key === 'ArrowDown' ? 1 : -1);
		}
	}

	function typeAhead(key: string): boolean {
		const now = Date.now();
		typed = now - typedAt < 600 ? typed + key : key;
		typedAt = now;
		const row = findRow(rows, typed, active);
		if (row >= 0) setActive(row);
		return true;
	}

	function onScroll(e: Event) {
		if (!menu || menu.contains(e.target as Node)) return;
		// A phone scrolls the page as its keyboard comes up for the search:
		// the list follows its field rather than closing.
		if (searching()) place();
		else close();
	}

	function onResize() {
		if (searching()) place();
		else close();
	}

	function onBlur() {
		close();
	}

	// Capture, on window: ahead of dialogs and shortcuts, so Escape closes the
	// list rather than the dialog under it.
	window.addEventListener('mousedown', onMouseDown, true);
	if (ios) {
		window.addEventListener('touchstart', onTouchStart, { capture: true, passive: true });
		window.addEventListener('touchend', onTouchEnd, { capture: true, passive: false });
	}
	window.addEventListener('keydown', onKeyDown, true);
	window.addEventListener('scroll', onScroll, true);
	window.addEventListener('resize', onResize);
	window.addEventListener('blur', onBlur);
	return () => {
		close();
		window.removeEventListener('mousedown', onMouseDown, true);
		window.removeEventListener('touchstart', onTouchStart, true);
		window.removeEventListener('touchend', onTouchEnd, true);
		window.removeEventListener('keydown', onKeyDown, true);
		window.removeEventListener('scroll', onScroll, true);
		window.removeEventListener('resize', onResize);
		window.removeEventListener('blur', onBlur);
	};
}
