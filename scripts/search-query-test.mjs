/**
 * Tests the Sessions search terms (tag:, type:, folder:, is:, -key:) and the
 * suggestions offered for the word being typed.
 *
 * Run: node scripts/search-query-test.mjs
 */

import { parseSearch, suggest, applySuggestion, tokenAt, allKeys, matchesSearch } from '../src/lib/sessions/search-query.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const ctx = {
	tags: [{ value: 'production', count: 3 }, { value: 'prod-db', count: 1 }, { value: 'web servers', count: 2 }, { value: 'lab' }],
	types: [{ value: 'ssh', label: 'SSH', count: 5 }, { value: 'rdp', label: 'RDP', count: 2 }],
	folders: [{ value: 'Office' }, { value: 'Home lab' }],
	is: [{ value: 'favorite' }, { value: 'open' }, { value: 'connected' }]
};

const p = parseSearch('web tag:prod -type:rdp folder:"Home lab" is:favorite box');
check('terms parsed', eq(p.terms, [
	{ key: 'tag', value: 'prod', neg: false },
	{ key: 'type', value: 'rdp', neg: true },
	{ key: 'folder', value: 'Home lab', neg: false },
	{ key: 'is', value: 'favorite', neg: false }
]), JSON.stringify(p.terms));
check('text left', p.text === 'web box', p.text);
check('word ending in a key is text', parseSearch('mytag:x').terms.length === 0);
check('key with no value is not a term', parseSearch('tag:').terms.length === 0);
check('unclosed quote still filters', eq(parseSearch('tag:"web ser').terms, [{ key: 'tag', value: 'web ser', neg: false }]));

const or = parseSearch('tag:prod AND tag:debian OR tag:lab');
check('OR splits groups, AND binds first', eq(or.groups.map((g) => g.map((x) => x.value)), [['prod', 'debian'], ['lab']]), JSON.stringify(or.groups));
check('OR and AND are not text', or.text === '', or.text);
check('lowercase or is text', parseSearch('tag:a or tag:b').text === 'or' && parseSearch('tag:a or tag:b').groups.length === 1);
check('OR without terms is text', parseSearch('web OR db').text === 'web OR db' && parseSearch('web OR db').groups.length === 0);
check('dangling OR ignored', parseSearch('tag:a OR').groups.length === 1);
const W = { folders: new Map(), tabs: new Map() };
const S = (tags) => ({ id: 'x', tags });
const q = parseSearch('tag:prod tag:debian OR tag:lab');
check('matches first group', matchesSearch(S(['prod', 'debian']), q, W));
check('matches second group', matchesSearch(S(['lab']), q, W));
check('half a group fails', !matchesSearch(S(['prod']), q, W));
check('negation inside OR', matchesSearch(S(['web']), parseSearch('tag:lab OR -tag:prod'), W) && !matchesSearch(S(['prod']), parseSearch('tag:lab OR -tag:prod'), W));
check('no terms passes', matchesSearch(S([]), parseSearch('web'), W));

check('token is the word at the caret', eq(tokenAt('abc tag:pr xyz', 10), { start: 4, end: 10, text: 'tag:pr' }));
check('quoted value is one word', tokenAt('tag:"web se', 11).start === 0);

const keys = (q, c = q.length) => suggest(q, c, ctx).items.map((s) => s.insert);
check('one letter offers nothing', eq(keys('t'), []));
check('two letters offer keys', eq(keys('ta'), ['tag:']));
check('ty offers type', eq(keys('ty'), ['type:']));
check('minus and a letter offer negated keys', eq(keys('-t'), ['-tag:', '-type:']));
check('a session name offers nothing', eq(keys('webserver'), []));
check('key with no values is not offered', eq(suggest('fo', 2, { ...ctx, folders: [] }).items, []));

check('tag: offers all tags', eq(keys('tag:'), ['tag:production', 'tag:prod-db', 'tag:"web servers"', 'tag:lab']));
check('tag:pro offers matching', eq(keys('tag:pro'), ['tag:production', 'tag:prod-db']));
check('starts before contains', eq(keys('folder:o'), ['folder:Office', 'folder:"Home lab"']), JSON.stringify(keys('folder:o')));
check('case ignored', eq(keys('TAG:PROD'), ['tag:production', 'tag:prod-db']));
check('negated values', eq(keys('-tag:la'), ['-tag:lab']), JSON.stringify(keys('-tag:la')));
check('type matches label', eq(keys('type:Rd'), ['type:rdp']));
check('typed in full: nothing left', eq(keys('tag:lab'), []));
check('tags already used are not offered', eq(suggest('tag:production tag:pro', 22, ctx, parseSearch('tag:production').terms).items.map((s) => s.insert), ['tag:prod-db']));
check('quoted typing matches', eq(keys('folder:"home'), ['folder:"Home lab"']));
check('counts carried', suggest('tag:prod', 8, ctx).items[0].count === 3);

const s1 = suggest('web ta', 6, ctx);
const a1 = applySuggestion('web ta', s1.token, s1.items[0]);
check('key inserted, caret after colon', a1.query === 'web tag:' && a1.caret === 8, JSON.stringify(a1));
const s2 = suggest(a1.query, a1.caret, ctx);
const a2 = applySuggestion(a1.query, s2.token, s2.items[0]);
check('value inserted with a space', a2.query === 'web tag:production ' && a2.caret === 19, JSON.stringify(a2));
const s3 = suggest('tag:pr web', 6, ctx);
const a3 = applySuggestion('tag:pr web', s3.token, s3.items[1]);
check('value inserted mid-text', a3.query === 'tag:prod-db web' && a3.caret === 12, JSON.stringify(a3));
const s4 = suggest('tag:pro', 5, ctx);
const a4 = applySuggestion('tag:pro', s4.token, s4.items[0]);
check('rest of the word replaced', a4.query === 'tag:production ', JSON.stringify(a4));

check('all keys on demand', eq(allKeys(ctx).map((s) => s.insert), ['tag:', 'type:', 'folder:', 'is:']));

console.log(failures ? `\n${failures} failed` : '\nAll passed');
process.exit(failures ? 1 : 0);
