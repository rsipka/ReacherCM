/**
 * Tests where a session's tab colour comes from: its own, the nearest
 * folder that says one, folder icon colours and tags as Settings allow,
 * and `none` stopping the walk.
 *
 * Run: node scripts/tab-colors-test.mjs
 */

import { resolveTabColor, inheritedTabColor } from '../src/lib/sessions/tab-colors.ts';
import { folderColorCss } from '../src/lib/data/palette.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};

const folders = new Map(
	[
		{ id: 'top', parent_id: null, tab_color: 'red' },
		{ id: 'mid', parent_id: 'top', color: 'blue' },
		{ id: 'leaf', parent_id: 'mid' },
		{ id: 'quiet', parent_id: 'top', tab_color: 'none', color: 'green' },
		{ id: 'iconOnly', parent_id: null, color: 'teal' },
		{ id: 'loopA', parent_id: 'loopB' },
		{ id: 'loopB', parent_id: 'loopA' }
	].map((f) => [f.id, f])
);
const red = folderColorCss('red');
const tags = () => ({ css: '#123456', tag: 'prod' });
const css = (r) => r?.css ?? null;

check('own colour wins', css(resolveTabColor({ tab_color: 'pink', folder_id: 'leaf' }, folders, 'set')) === folderColorCss('pink'));
check('own none: no colour, whatever the folder', resolveTabColor({ tab_color: 'none', folder_id: 'top' }, folders, 'tags', tags) === null);
check('unknown own colour falls back to the folder', css(resolveTabColor({ tab_color: 'mauve', folder_id: 'top' }, folders, 'set')) === red);
check('set: walks past icon colours up to a tab colour', css(resolveTabColor({ folder_id: 'leaf' }, folders, 'set')) === red);
const icon = resolveTabColor({ folder_id: 'leaf' }, folders, 'folder-icons');
check('folder-icons: nearest folder icon colour first', icon?.css === folderColorCss('blue') && icon.from === 'folder-icon' && icon.by === 'mid');
check('folder none stops the walk', resolveTabColor({ folder_id: 'quiet' }, folders, 'tags', tags) === null);
check('icon colour only counts when allowed', resolveTabColor({ folder_id: 'iconOnly' }, folders, 'set') === null);
check('tags: used when no folder gives one', css(resolveTabColor({ folder_id: null, tags: ['prod'] }, folders, 'tags', tags)) === '#123456');
check('tags: not used below folder-icons', resolveTabColor({ folder_id: null, tags: ['prod'] }, folders, 'folder-icons', tags) === null);
check('off: nothing', resolveTabColor({ tab_color: 'red' }, folders, 'off') === null);
check('a folder loop ends', inheritedTabColor('loopA', folders, 'tags') === null);
check('missing folder: none', inheritedTabColor('gone', folders, 'folder-icons') === null);

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
