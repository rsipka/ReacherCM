// The web app reads and saves a fixed RDP size by the app's rules
// (parse_resolution in src-tauri/src/rdp/options.rs).
import assert from 'node:assert/strict';
import { fixedSize, savedResolution } from '../web/src/lib/rdp-size.ts';

assert.deepEqual(fixedSize('1920x1080'), { width: 1920, height: 1080 });
assert.deepEqual(fixedSize('1280 X 720'), { width: 1280, height: 720 });
assert.deepEqual(fixedSize(' 800×600 '), { width: 800, height: 600 });
assert.equal(fixedSize('199x600'), null);
assert.equal(fixedSize('800x8193'), null);
assert.equal(fixedSize('wide'), null);
assert.equal(fixedSize(''), null);
assert.equal(fixedSize(null), null);

// Left alone, the saved text stays as it was.
assert.equal(savedResolution('1280 X 720', '1280 X 720'), '1280 X 720');
// A new choice is written the usual way; following the tab saves nothing.
assert.equal(savedResolution('1920x1080', '1280 X 720'), '1920x1080');
assert.equal(savedResolution('1280 X 720', undefined), '1280x720');
assert.equal(savedResolution('', '1280 X 720'), null);
assert.equal(savedResolution('nonsense', undefined), null);

console.log('web rdp size: ok');
