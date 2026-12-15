/**
 * Every `web.*`, `files.*` and `explorer.*` string the web app names
 * literally (also inside a ternary) must be in the English locale; the
 * locale check only compares locales with each other, so a key removed
 * while a page still used it went unnoticed.
 *
 * Run: npm run web-strings:test
 */
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';

const root = new URL('..', import.meta.url).pathname;
const en = JSON.parse(readFileSync(join(root, 'src/lib/i18n/locales/en.json'), 'utf-8'));
const used = new Map();
function walk(dir) {
	for (const name of readdirSync(dir)) {
		const path = join(dir, name);
		if (name === 'wasm' || name === 'node_modules') continue;
		if (statSync(path).isDirectory()) walk(path);
		else if (/\.(svelte|ts)$/.test(name)) {
			for (const m of readFileSync(path, 'utf-8').matchAll(/['"`]((?:web|files|explorer)\.[a-z0-9_]+)['"`]/g)) {
				if (!used.has(m[1])) used.set(m[1], path.slice(root.length));
			}
		}
	}
}
walk(join(root, 'web/src'));
const missing = [...used].filter(([key]) => !(key in en));
for (const [key, file] of missing) console.log(`  FAIL  ${key} (used in ${file}) is not in en.json`);
if (missing.length) process.exit(1);
console.log(`All ${used.size} strings found`);
