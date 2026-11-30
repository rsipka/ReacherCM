/**
 * Tests how the full-pane file manager's F5/F6 dialog reads its target.
 * Node strips the TypeScript types on import.
 *
 * Run: node scripts/copy-target-test.mjs
 */

import { parseTarget, joinPath, asFolder, nameSelection } from '../src/lib/explorer/copy-target.ts';

let failures = 0;
const eq = (name, got, want) => {
	const a = JSON.stringify(got);
	const b = JSON.stringify(want);
	if (a === b) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name}\n        got ${a}\n        want ${b}`);
	}
};

console.log('\nServer side');
eq('full path, new name', parseTarget('remote', '/srv/www', '/srv/www/b.txt'), { kind: 'there', dir: '/srv/www', name: 'b.txt' });
eq('folder with slash', parseTarget('remote', '/srv/www', '/tmp/'), { kind: 'there', dir: '/tmp' });
eq('root folder', parseTarget('remote', '/srv', '/'), { kind: 'there', dir: '/' });
eq('file in root', parseTarget('remote', '/srv', '/a'), { kind: 'there', dir: '/', name: 'a' });
eq('relative path', parseTarget('remote', '/srv', 'sub/a.txt'), { kind: 'there', dir: '/srv/sub', name: 'a.txt' });
eq('bare name stays here', parseTarget('remote', '/srv', '  new.txt '), { kind: 'here', name: 'new.txt' });
eq('backslash is part of a server name', parseTarget('remote', '/srv', 'a\\b'), { kind: 'here', name: 'a\\b' });
eq('empty', parseTarget('remote', '/srv', '   '), undefined);
eq('dot dot', parseTarget('remote', '/srv', '..'), undefined);
eq('ends in ..', parseTarget('remote', '/srv', '/srv/..'), undefined);

console.log('\nThis computer');
eq('unix path', parseTarget('local', '/home/u', '/home/u/x/y.log'), { kind: 'there', dir: '/home/u/x', name: 'y.log' });
eq('windows path', parseTarget('local', 'C:\\Users\\u', 'C:\\Temp\\y.log'), { kind: 'there', dir: 'C:\\Temp', name: 'y.log' });
eq('windows drive root', parseTarget('local', 'C:\\Users\\u', 'D:\\y.log'), { kind: 'there', dir: 'D:\\', name: 'y.log' });
eq('windows folder', parseTarget('local', 'C:\\Users\\u', 'C:\\Temp\\'), { kind: 'there', dir: 'C:\\Temp' });
eq('windows drive folder', parseTarget('local', 'C:\\Users\\u', 'D:\\'), { kind: 'there', dir: 'D:\\' });
eq('windows relative', parseTarget('local', 'C:\\Users\\u', 'docs\\a.txt'), { kind: 'there', dir: 'C:\\Users\\u\\docs', name: 'a.txt' });
eq('bare name', parseTarget('local', 'C:\\Users\\u', 'b.txt'), { kind: 'here', name: 'b.txt' });

console.log('\nJoining and selection');
eq('join server', joinPath('remote', '/srv', 'a'), '/srv/a');
eq('join server root', joinPath('remote', '/', 'a'), '/a');
eq('join windows', joinPath('local', 'C:\\Users', 'a'), 'C:\\Users\\a');
eq('join windows root', joinPath('local', 'C:\\', 'a'), 'C:\\a');
eq('folder form', asFolder('remote', '/srv'), '/srv/');
eq('folder form root', asFolder('remote', '/'), '/');
eq('folder form windows', asFolder('local', 'C:\\Users'), 'C:\\Users\\');
eq('select name without extension', nameSelection('/srv/report.tar.gz', false), [5, 15]);
eq('select dotfile whole', nameSelection('/srv/.bashrc', false), [5, 12]);
eq('select folder name whole', nameSelection('/srv/my.dir', true), [5, 11]);

console.log(failures ? `\n${failures} failed` : '\nAll passed');
process.exit(failures ? 1 : 0);
