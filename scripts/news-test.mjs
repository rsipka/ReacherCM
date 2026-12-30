// Which news items (src/lib/news/news.ts) and organization messages
// (src/lib/news/messages.ts) a device shows.
//   npm run news:test
import assert from 'node:assert/strict';
import test from 'node:test';
import { compareVersions, currentNews, lastDay, localized, markSeen, SEEN_LIMIT, today, unseenNews } from '../src/lib/news/news.ts';
import { currentMessages, itemsFor, messageItem, messageKey, startMessages, unreportedMessages } from '../src/lib/news/messages.ts';

const ctx = { day: '2026-12-29', version: '26.12.3', platform: 'linux' };
const item = (id, extra = {}) => ({ id, date: '2026-12-20', title: id, body: '', ...extra });

test('versions compare as date versions with dev tags', () => {
	assert.equal(compareVersions('26.12.3', '26.12.3'), 0);
	assert.equal(compareVersions('26.12.10', '26.12.9'), 1);
	assert.equal(compareVersions('26.12.3-dev.2', '26.12.3'), -1);
	assert.equal(compareVersions('26.12.3-dev.10', '26.12.3-dev.9'), 1);
	assert.equal(compareVersions('v27.1.1', '26.12.3'), 1);
});

test('an item is shown from its date until its last day, 30 days by default', () => {
	assert.equal(lastDay(item('a')), '2027-01-19');
	assert.equal(lastDay(item('a', { until: '2026-12-25' })), '2026-12-25');
	const list = [
		item('future', { date: '2026-12-30' }),
		item('expired', { until: '2026-12-28' }),
		item('old', { date: '2026-11-01' }),
		item('today', { date: '2026-12-29' }),
		item('last-day', { until: '2026-12-29' }),
	];
	assert.deepEqual(currentNews(list, ctx).map((i) => i.id), ['today', 'last-day']);
});

test('platform and version limits', () => {
	const list = [
		item('win', { platforms: ['windows'] }),
		item('linux', { platforms: ['linux', 'macos'] }),
		item('newer', { minVersion: '26.12.4' }),
		item('from', { minVersion: '26.12.3' }),
		item('older', { maxVersion: '26.12.2' }),
		item('up-to', { maxVersion: '26.12.3' }),
		item('dev-too', { minVersion: '26.12.3-dev.1' }),
	];
	assert.deepEqual(currentNews(list, ctx).map((i) => i.id), ['linux', 'from', 'up-to', 'dev-too']);
});

test('newest first, seen ones left out', () => {
	const list = [item('a', { date: '2026-12-10' }), item('b', { date: '2026-12-28' }), item('c', { date: '2026-12-15' })];
	assert.deepEqual(currentNews(list, ctx).map((i) => i.id), ['b', 'c', 'a']);
	assert.deepEqual(unseenNews(list, ctx, ['b']).map((i) => i.id), ['c', 'a']);
	assert.deepEqual(unseenNews(list, ctx, ['a', 'b', 'c']), []);
});

test('the seen list keeps the newest ids, capped', () => {
	assert.deepEqual(markSeen(['a', 'b'], ['b', 'c']), ['a', 'b', 'c']);
	const many = Array.from({ length: SEEN_LIMIT }, (_, i) => `n${i}`);
	const next = markSeen(many, ['new']);
	assert.equal(next.length, SEEN_LIMIT);
	assert.equal(next.at(-1), 'new');
	assert.ok(!next.includes('n0'));
});

test('translations by locale, falling back to the posted text', () => {
	const it = item('t', { title: 'Hello', body: 'Body', translations: { cs: { title: 'Ahoj' }, de: { title: ' ', body: 'Text' } } });
	assert.deepEqual(localized(it, 'cs'), { title: 'Ahoj', body: 'Body' });
	assert.deepEqual(localized(it, 'cs-CZ'), { title: 'Ahoj', body: 'Body' });
	assert.deepEqual(localized(it, 'de'), { title: 'Hello', body: 'Text' });
	assert.deepEqual(localized(it, 'fr'), { title: 'Hello', body: 'Body' });
});

test('today is the local date', () => {
	assert.equal(today(new Date(2026, 0, 5, 23, 30)), '2026-01-05');
});

const alex = { server: 'https://sync.example.com/', username: 'alex', deviceId: 'd1' };
const message = (id, extra = {}) => ({ id, organizationName: 'Example Team', title: id, body: '', persistent: false, createdAt: '2026-01-05T12:00:00Z', seen: false, ...extra });

test('organization messages: once per account, persistent ones at every start', () => {
	const list = [
		message('new'),
		message('seen-elsewhere', { seen: true }),
		message('seen-here'),
		message('always', { persistent: true, seen: true }),
		message('last-day', { until: ctx.day }),
		message('ended', { persistent: true, until: '2026-12-28' }),
	];
	const answer = { account: alex, messages: list };
	const seen = [messageKey(alex, message('seen-here')), 'new'];
	assert.deepEqual(startMessages(answer, ctx.day, seen).map((m) => m.id), ['new', 'always', 'last-day']);
	assert.deepEqual(currentMessages(list, ctx.day).length, 5);
	assert.deepEqual(unreportedMessages(answer, seen).map((m) => m.id), ['seen-here']);
	// The same account signed in again keeps what it was shown here.
	assert.deepEqual(unreportedMessages({ ...answer, account: { ...alex, deviceId: 'd2' } }, seen).length, 1);
});

test('what one account was shown does not count for another', () => {
	const seen = [messageKey(alex, message('a'))];
	for (const other of [{ ...alex, username: 'sam' }, { ...alex, server: 'https://other.example.com/' }]) {
		const answer = { account: other, messages: [message('a')] };
		assert.equal(startMessages(answer, ctx.day, seen).length, 1);
		assert.deepEqual(unreportedMessages(answer, seen), []);
	}
});

test('a changed sign-in takes its messages out of the popup, not the news', () => {
	const list = [messageItem(alex, message('a')), item('news')];
	assert.equal(itemsFor(list, { ...alex }).length, 2);
	for (const next of [null, { ...alex, deviceId: 'd2' }, { ...alex, username: 'sam' }, { ...alex, server: 'https://other.example.com/' }]) {
		assert.deepEqual(itemsFor(list, next).map((i) => i.id), ['news']);
	}
});

test('a message as a popup item', () => {
	const it = messageItem(alex, message('a', { title: 'Hi', body: 'Text' }));
	assert.equal(it.id, messageKey(alex, message('a')));
	assert.equal(it.date, today(new Date('2026-01-05T12:00:00Z')));
	assert.deepEqual(localized(it, 'cs'), { title: 'Hi', body: 'Text' });
	assert.match(messageItem(alex, message('b', { createdAt: 'nonsense' })).date, /^\d{4}-\d\d-\d\d$/);
});
