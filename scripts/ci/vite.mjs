import { spawn } from 'node:child_process';
import { once } from 'node:events';
import path from 'node:path';

// Spawn Vite directly. Killing an npx wrapper leaves its server holding
// the project's dev lock when the next Playwright suite starts.
export function startVite(root, port) {
	const cli = path.join(root, 'node_modules/vite/bin/vite.js');
	const vite = spawn(process.execPath, [cli, 'dev', '--port', String(port), '--strictPort'], {
		cwd: root,
		stdio: ['ignore', 'pipe', 'pipe'],
	});
	const cleanup = () => vite.kill();
	process.once('exit', cleanup);
	vite.once('exit', () => process.off('exit', cleanup));
	return vite;
}

export async function stopVite(vite) {
	if (vite.exitCode !== null || vite.signalCode !== null) return;
	const exited = once(vite, 'exit');
	vite.kill();
	const timer = setTimeout(() => vite.kill('SIGKILL'), 5000);
	try {
		await exited;
	} finally {
		clearTimeout(timer);
	}
}
