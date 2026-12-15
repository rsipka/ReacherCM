// A new native module imported by the browser crate must also trigger web CI.
import { readFileSync, readdirSync } from 'node:fs';
import { join, matchesGlob, relative, resolve } from 'node:path';

const workflow = readFileSync('.github/workflows/build-check.yml', 'utf8');
const web = workflow.split('\n            web:\n')[1].split('\n            mobile:\n')[0];
const patterns = [...web.matchAll(/- '([^'!]+)'/g)].map((match) => match[1]);
for (const crate of ['web-ssh', 'vault-reader']) {
	const root = `src-tauri/crates/${crate}/src`;
	for (const file of readdirSync(root, { recursive: true, withFileTypes: true })) {
		if (!file.isFile() || !file.name.endsWith('.rs')) continue;
		const source = readFileSync(join(file.parentPath, file.name), 'utf8');
		for (const [, path] of source.matchAll(/#\[path\s*=\s*"([^"]+)"\]/g)) {
			const input = relative('.', resolve(file.parentPath, path));
			if (!patterns.some((pattern) => matchesGlob(input, pattern))) {
				throw new Error(`Add ${input} to the web paths in build-check.yml`);
			}
		}
	}
}
