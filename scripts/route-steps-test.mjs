/**
 * Tests the route ("Connect through") the session editor shows and saves
 * (#lib/utils/route): what an older session reads as, and which fields a
 * route is saved in so older builds keep working.
 *
 * Run: node --import ./scripts/resolve-lib.mjs scripts/route-steps-test.mjs
 */

import { routeOf, routeToSave, tidyRoute } from '../src/lib/utils/route.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name} ${extra}`);
	}
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const proxy = { proxy_type: 'socks5', host: 'proxy.example', port: 1080 };
const wg = { type: 'wireguard', id: 'office' };
const p = { type: 'proxy', ...proxy };
const ssh = { type: 'ssh', session_id: 'bastion' };

// Read
check('SSH: tunnel then proxy', same(routeOf({ kind: 'ssh', wireguard_id: 'office', proxy }), [wg, p]));
check('SSH: a proxy behind jump hosts was never used', same(routeOf({ kind: 'ssh', proxy, jump_chain: [{}] }), []));
check('VNC: its SSH session', same(routeOf({ kind: 'vnc', via_session_id: 'bastion', wireguard_id: 'office' }), [ssh]));
check('RDP: a stray via_session_id is not its own', same(routeOf({ kind: 'rdp', via_session_id: 'bastion', wireguard_id: 'office' }), [wg]));
check('route wins', same(routeOf({ kind: 'rdp', wireguard_id: 'x', route: [wg, ssh] }), [wg, ssh]));

// Save
check('nothing', same(routeToSave('rdp', []), { route: null, wireguard_id: null, proxy: null, via_session_id: null }));
check('a tunnel alone: the old field only', same(routeToSave('rdp', [wg]), { route: null, wireguard_id: 'office', proxy: null, via_session_id: null }));
check('SSH proxy alone: the old field only', routeToSave('ssh', [p]).route === null && routeToSave('ssh', [p]).proxy?.host === 'proxy.example');
check('VNC SSH session alone: the old field only', same(routeToSave('vnc', [ssh]), { route: null, wireguard_id: null, proxy: null, via_session_id: 'bastion' }));
const chain = routeToSave('rdp', [wg, p, ssh]);
check('a chain: as a route, with the tunnel for older builds', same(chain.route, [wg, p, ssh]) && chain.wireguard_id === 'office' && chain.proxy === null);
check('RDP proxy alone: a route (older builds had none)', same(routeToSave('rdp', [p]).route, [p]));
check('no route for a serial port', same(routeToSave('serial', [p]), { route: null, wireguard_id: null, proxy: null, via_session_id: null }));

// Tidy
check('WireGuard only first', same(tidyRoute([p, wg]), [p]));
check('empty steps go', same(tidyRoute([{ type: 'proxy', proxy_type: 'http', host: ' ', port: 8080 }, { type: 'ssh', session_id: '' }, ssh]), [ssh]));

if (failures) {
	console.log(`\n${failures} failed`);
	process.exit(1);
}
console.log('\nall passed');
