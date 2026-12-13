// Builds the vault reader (src-tauri/crates/vault-reader) as WebAssembly for
// the web app: web/src/wasm/. Needs the wasm32-unknown-unknown Rust target
// and wasm-bindgen-cli of the version in the crate's Cargo.lock:
//   rustup target add wasm32-unknown-unknown
//   cargo install wasm-bindgen-cli --version <version>
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const crate = `${root}src-tauri/crates/vault-reader`;
const lock = readFileSync(`${crate}/Cargo.lock`, 'utf-8');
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

execFileSync(
	'cargo',
	['build', '--release', '--target', 'wasm32-unknown-unknown', '--features', 'wasm'],
	{ cwd: crate, stdio: 'inherit' }
);
execFileSync(
	'wasm-bindgen',
	[
		'--target', 'web',
		'--out-dir', `${root}web/src/wasm`,
		`${crate}/target/wasm32-unknown-unknown/release/reachercm_vault_reader.wasm`
	],
	{ stdio: 'inherit' }
);
console.log('Built web/src/wasm');
