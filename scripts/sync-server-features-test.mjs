/**
 * Tests the sync server feature check in Node.
 *
 * Run: npm run sync-server-features:test
 */

import {
	APP_SYNC_FEATURES,
	needsServerUpdate,
	noticeKey,
	serverCompatibility,
} from '../src/lib/sync/server-features.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}${extra ? '\n        ' + extra : ''}`);
	}
};

const all = Object.keys(APP_SYNC_FEATURES);
const current = { version: 'v1', commit: 'abc', features: [...all, 'mobile_sign_in', 'future_thing'] };

const legacy = serverCompatibility(null);
check('a server without a feature list is unknown', legacy.unknown && legacy.missing.length === 0);
check('an unknown server needs an update notice', needsServerUpdate(legacy, 0));

const full = serverCompatibility(current);
check('a current server misses nothing', !full.unknown && full.missing.length === 0, JSON.stringify(full));
check('a current server needs no notice', !needsServerUpdate(full, 0));
check('missing preferences alone still need a notice', needsServerUpdate(full, 2));

const older = serverCompatibility({ ...current, features: all.filter((f) => f !== 'terminal_history') });
check('a missing feature is named', older.missing.length === 1 && older.missing[0] === 'terminal_history');
check('a missing feature needs a notice', needsServerUpdate(older, 0));

check('every feature has a label key', all.every((f) => APP_SYNC_FEATURES[f].startsWith('sync_server.feature_')));
check('notice keys change with the build',
	noticeKey('https://sync.example.com', current) !== noticeKey('https://sync.example.com', { ...current, commit: 'def' })
	&& noticeKey('https://sync.example.com', null).endsWith('#legacy'));

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
