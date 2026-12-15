// Shared browser inputs must trigger web CI even when changed on their own.
import { readFileSync, readdirSync } from 'node:fs';
import { join, matchesGlob, relative, resolve } from 'node:path';

const workflow = readFileSync('.github/workflows/build-check.yml', 'utf8');
const web = workflow.split('\n            web:\n')[1].split('\n            mobile:\n')[0];
const patterns = [...web.matchAll(/- '([^']+)'/g)].map((match) => match[1]);
function requireCoverage(input) {
	const included = patterns.some((p) => !p.startsWith('!') && matchesGlob(input, p));
	const excluded = patterns.some((p) => p.startsWith('!') && matchesGlob(input, p.slice(1)));
	if (!included || excluded) throw new Error(`Add ${input} to the web paths in build-check.yml`);
}

// The web app imports #lib modules from TS, Svelte and Vite config, including
// dynamically loaded modules. Check the entire shared tree so indirect imports
// and type-only dependencies stay covered without parsing three languages.
for (const file of readdirSync('src/lib', { recursive: true, withFileTypes: true })) {
	if (file.isFile() && /\.(?:[cm]?[jt]sx?|svelte|json|css)$/.test(file.name)) {
		requireCoverage(join(file.parentPath, file.name));
	}
}

for (const crate of ['web-ssh', 'vault-reader']) {
	const root = `src-tauri/crates/${crate}/src`;
	for (const file of readdirSync(root, { recursive: true, withFileTypes: true })) {
		if (!file.isFile() || !file.name.endsWith('.rs')) continue;
		const source = readFileSync(join(file.parentPath, file.name), 'utf8');
		for (const [, path] of source.matchAll(/#\[path\s*=\s*"([^"]+)"\]/g)) {
			const input = relative('.', resolve(file.parentPath, path));
			requireCoverage(input);
		}
	}
}
