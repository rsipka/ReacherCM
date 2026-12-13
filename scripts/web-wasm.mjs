// Builds the web app's WebAssembly: the vault reader (src-tauri/crates/
// vault-reader) and SSH through Reacher Link (src-tauri/crates/web-ssh),
// into web/src/wasm/. Needs the wasm32-unknown-unknown Rust target
// and wasm-bindgen-cli of the version in the crate's Cargo.lock:
//   rustup target add wasm32-unknown-unknown
//   cargo install wasm-bindgen-cli --version <version>
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const crates = [
	{ dir: `${root}src-tauri/crates/vault-reader`, wasm: 'reachercm_vault_reader', features: ['--features', 'wasm'] },
	{ dir: `${root}src-tauri/crates/web-ssh`, wasm: 'reachercm_web_ssh', features: [] }
];
const lock = readFileSync(`${crates[0].dir}/Cargo.lock`, 'utf-8');
const wanted = /name = "wasm-bindgen"\nversion = "([^"]+)"/.exec(lock)?.[1];

let installed = '';
try {
	installed = execFileSync('wasm-bindgen', ['--version'], { encoding: 'utf-8' }).trim().split(' ')[1];
} catch {
	console.error(`wasm-bindgen is not installed: cargo install wasm-bindgen-cli --version ${wanted}`);
	process.exit(1);
}
if (wanted && installed !== wanted) {
	console.error(`wasm-bindgen ${installed} does not match the crate's ${wanted}: cargo install wasm-bindgen-cli --version ${wanted}`);
	process.exit(1);
}

for (const crate of crates) {
	execFileSync('cargo', ['build', '--release', '--target', 'wasm32-unknown-unknown', ...crate.features], {
		cwd: crate.dir,
		stdio: 'inherit'
	});
	execFileSync(
		'wasm-bindgen',
		[
			'--target', 'web',
			'--out-dir', `${root}web/src/wasm`,
			`${crate.dir}/target/wasm32-unknown-unknown/release/${crate.wasm}.wasm`
		],
		{ stdio: 'inherit' }
	);
}
console.log('Built web/src/wasm');
