/**
 * Tests multi-monitor workspaces (#lib/terminal/workspaces): what a saved
 * workspace keeps, how it reads back, and where each window opens when the
 * screens are the same, changed, or gone.
 *
 * Run: node --import ./scripts/resolve-lib.mjs scripts/workspaces-test.mjs
 */

import { makeWorkspace, parseWorkspace, parseSavedLayouts, placeWindows, describeWorkspace, workspaceLeaves, screenThere, STACK_STEP } from '../src/lib/terminal/workspaces.ts';
import { toPlacement, restoreRect } from '../src/lib/terminal/float-windows.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// A laptop (main screen) with a monitor to its left and one above, in physical pixels.
const laptop = { name: 'eDP-1', position: { x: 0, y: 0 }, size: { width: 2880, height: 1800 }, scaleFactor: 2 };
const left = { name: 'DP-1', position: { x: -2560, y: 0 }, size: { width: 2560, height: 1440 }, scaleFactor: 1 };
const top = { name: 'DP-2', position: { x: 0, y: -2160 }, size: { width: 3840, height: 2160 }, scaleFactor: 1.5 };
const desk = [laptop, left, top];

const mainP = toPlacement({ x: 100, y: 80, width: 1600, height: 1000 }, false, desk);
const leftP = toPlacement({ x: -2560, y: 0, width: 2560, height: 1400 }, true, desk);
const topP = toPlacement({ x: 0, y: -2160, width: 3840, height: 2160 }, false, desk, true);
const S = (id) => ({ session: id });
const main = { placement: mainP, tabs: [S('a')], tree: null };
const w1 = { placement: leftP, tabs: [S('b'), S('c')], tree: { kind: 'split', dir: 'row', ratio: 0.4, a: { kind: 'pane', leaf: S('b') }, b: { kind: 'pane', leaf: S('c') } } };
const w2 = { placement: topP, tabs: [{ local: true }], tree: null };

console.log('\nsaving');
const ws = makeWorkspace(main, [w1, w2]);
check('a workspace keeps every window', ws && ws.windows.length === 2);
check('full screen is kept', topP.fullscreen === true && leftP.fullscreen === undefined);
check('its tabs, main first, splits in order', eq(workspaceLeaves(ws), [S('a'), S('b'), S('c'), { local: true }]));
check('a floating window with nothing to open again is left out', makeWorkspace(main, [{ placement: leftP, tabs: [], tree: null }]).windows.length === 0);
check('an empty main window still keeps its place', makeWorkspace({ placement: mainP, tabs: [], tree: null }, [w1]).main.placement !== null);
check('nothing that opens again: nothing saved', makeWorkspace({ placement: mainP, tabs: [], tree: null }, []) === null);

console.log('\nreading back');
const json = JSON.parse(JSON.stringify(ws));
check('a workspace reads back as saved', eq(parseWorkspace(json), ws));
const list = parseSavedLayouts([
	{ id: '1', name: 'Desk', tree: null, workspace: json },
	{ id: '2', name: 'Split', tree: { kind: 'split', dir: 'row', ratio: 0.5, a: { kind: 'pane', leaf: S('x') }, b: { kind: 'pane', leaf: S('y') } } },
	{ id: '3', name: 'Broken', workspace: { main: null, windows: 'x' } },
	{ id: 4, name: 'No id', workspace: json },
	'junk'
]);
check('workspaces and plain layouts read back together, junk dropped', eq(list.map((l) => l.name), ['Desk', 'Split']));
check('a plain layout has no workspace', list[1].workspace === undefined && list[0].tree === null);
check('a junk window inside is dropped', parseWorkspace({ ...json, windows: [...json.windows, { tabs: [{ nope: 1 }] }] }).windows.length === 2);
check('an old place without full screen reads back', parseWorkspace({ main: { placement: { ...mainP }, tabs: [S('a')], tree: null }, windows: [] }) !== null);

console.log('\nopening at the same desk');
const at = placeWindows([mainP, leftP, topP], desk);
check('each window goes back on its screen', eq(at[0], restoreRect(mainP, desk)) && at[1].x === -2560 && at[2].y === -2160);
check('maximized and full screen come back', at[1].maximized === true && at[2].fullscreen === true);
check('a window without a place opens where the system puts it', placeWindows([null], desk)[0] === null);

console.log('\nopening away from the desk (laptop only)');
const away = placeWindows([mainP, leftP, topP], [laptop]);
check('the main window stays on the laptop', eq(away[0], restoreRect(mainP, [laptop])));
check('windows of missing screens land on the laptop', away.slice(1).every((r) => r.x >= 0 && r.y >= 0 && r.x + r.width <= 2880 && r.y + r.height <= 1800));
check('and are stacked, not on top of each other', away[2].x - away[1].x === STACK_STEP || away[2].y - away[1].y === STACK_STEP, JSON.stringify(away));
check('a window put there for a missing screen does not go full screen', !away[2].fullscreen);
check('screen there by name', screenThere(leftP, desk) && !screenThere(leftP, [laptop]));

console.log('\nopening with a screen swapped for a bigger one of the same name');
const bigger = { ...left, size: { width: 3840, height: 2160 } };
const swapped = placeWindows([leftP], [laptop, bigger]);
check('it goes on that screen, scaled', swapped[0].x === -2560 && swapped[0].width === 3840);

console.log('\ndescribing');
check('windows and screens counted', eq(describeWorkspace(ws, desk), { windows: 3, screens: 3, missing: 0 }));
check('missing screens counted', eq(describeWorkspace(ws, [laptop]), { windows: 3, screens: 3, missing: 2 }));
check('screens unknown yet: none missing', describeWorkspace(ws, null).missing === 0);

console.log(`\n${failures === 0 ? 'All passed' : `${failures} failed`}`);
process.exit(failures === 0 ? 0 : 1);
