/**
 * Tests the tag rules: markers, the order they are drawn in, shared vault
 * looks before the user's own, and tag: search terms.
 *
 * Run: node scripts/tags-test.mjs
 */

import { parseTags, markersFor, resolveStyle, parseTagQuery, matchesTagQuery, renameIn, removeFrom, tagColorCss, countTags, hasTag } from '../src/lib/sessions/tags.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const all = [
	{ vaultId: null, styles: [
		{ name: 'production', shape: 'circle', color: 'red' },
		{ name: 'dev', shape: 'square', color: 'green' },
		{ name: 'quiet', shape: 'none' },
		{ name: 'web', shape: 'hexagon', color: '#123abc' }
	] },
	{ vaultId: 'team', styles: [{ name: 'Production', shape: 'hexagon', color: 'purple' }] }
];

check('parseTags trims and drops case duplicates', eq(parseTags(' a, B ,, b, c'), ['a', 'B', 'c']));
check('hasTag ignores case', hasTag(['Prod'], 'prod') && !hasTag(['prod'], 'dev'));

check('own look for own items', resolveStyle(all, 'PRODUCTION', null).color === 'red');
check('shared vault look first', resolveStyle(all, 'production', 'team').color === 'purple');
check('own look when shared vault has none', resolveStyle(all, 'dev', 'team').color === 'green');
check('no look, no style', resolveStyle(all, 'other', null) === undefined);

const m = markersFor(all, ['web', 'quiet', 'other', 'dev', 'production'], null);
check('markers only for shapes, in catalogue order', eq(m.map((x) => x.tag), ['production', 'dev', 'web']), JSON.stringify(m));
const ms = markersFor(all, ['dev', 'production'], 'team');
check('shared vault looks come first', eq(ms.map((x) => [x.tag, x.shape]), [['production', 'hexagon'], ['dev', 'square']]));

const q = parseTagQuery('tag:prod web -tag:"old box" TAG:Linux');
check('tag terms parsed', eq(q, { include: ['prod', 'Linux'], exclude: ['old box'], text: 'web' }), JSON.stringify(q));
check('all includes must match', matchesTagQuery(q, ['Prod', 'linux']) && !matchesTagQuery(q, ['prod']));
check('excluded tag fails', !matchesTagQuery(q, ['prod', 'linux', 'Old Box']));
check('no terms passes', matchesTagQuery(parseTagQuery('plain'), []));
const tq = parseTagQuery('tag:prod AND tag:debian OR tag:lab web');
check('OR groups in tag queries', matchesTagQuery(tq, ['lab']) && matchesTagQuery(tq, ['prod', 'debian']) && !matchesTagQuery(tq, ['prod']) && tq.text === 'web', JSON.stringify(tq));
check('OR without terms is text', parseTagQuery('a OR b').text === 'a OR b');
check('word containing tag: is not a term', eq(parseTagQuery('mytag:x').include, []));

check('rename keeps place', eq(renameIn(['a', 'Prod', 'b'], 'prod', 'production'), ['a', 'production', 'b']));
check('rename onto existing merges', eq(renameIn(['dev', 'development'], 'dev', 'Development'), ['Development']));
check('remove ignores case', eq(removeFrom(['A', 'b'], 'a'), ['b']));

check('colour names and hex', tagColorCss('red') === '#ef4444' && tagColorCss('#AbCdEf') === '#AbCdEf' && tagColorCss('url(x)') === undefined);
check('counts tags', eq(countTags([['a', 'B'], ['b'], null]), [{ name: 'a', count: 1 }, { name: 'B', count: 2 }]));

console.log(failures ? `\n${failures} failed` : '\nAll passed');
process.exit(failures ? 1 : 0);
