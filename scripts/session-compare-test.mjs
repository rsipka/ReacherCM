/**
 * Tests comparing sessions side by side (#lib/sessions/compare): which
 * settings become rows, which differ, and which are masked as secrets.
 *
 * Run: node --import ./scripts/resolve-lib.mjs scripts/session-compare-test.mjs
 */

import { compareSessions, handlesIn, labelFor, sessionSettings, withSameHandles } from '../src/lib/sessions/compare.ts';

let failures = 0;
const check = (name, cond, extra = '') => {
	if (cond) console.log(`  PASS  ${name}`);
	else {
		failures++;
		console.log(`  FAIL  ${name} ${extra}`);
	}
};

const en = {
	'session.name': 'Session name', 'session.host': 'Host', 'session.port': 'Port', 'session.password': 'Password',
	'session.jump_host': 'Jump host', 'session.auth_method': 'Authentication', 'session.auth_password': 'Password',
	'session.auth_key': 'Key', 'session.protocol_ssh': 'SSH', 'session.protocol_rdp': 'Remote desktop (RDP)',
	'session.protocol_rdp_short': 'RDP', 'session.rdp_resolution': 'Desktop size', 'session.folder': 'Folder',
	'session.custom_fields': 'Custom fields', 'common.yes': 'Yes', 'common.no': 'No'
};
const tr = (k) => en[k];

const a = {
	id: 'a', name: 'web-1', host: '10.0.0.1', port: 22, username: 'root', folder_id: 'f1', tags: ['b', 'a'], order: 3,
	auth_method: { type: 'Password', password: 'secret-a' },
	jump_chain: [{ host: 'jump.example.com', port: 22, username: 'ops', auth_method: { type: 'Key', path: '~/.ssh/id', passphrase: 'pp' } }],
	custom_fields: [{ name: 'Rack', value: 'R1' }, { name: 'PIN', value: '1234', hidden: true }],
	host_keys: [{ host: 'x', fingerprint: 'y' }],
	favorite: false
};
const b = {
	id: 'b', name: 'web-2', host: '10.0.0.2', port: 22, username: 'root', folder_id: 'f1', tags: ['a', 'b'], order: 9,
	auth_method: { type: 'Password', password: 'secret-b' },
	custom_fields: [{ name: 'Rack', value: 'R1' }],
	favorite: false
};
const rdp = { id: 'c', name: 'win', host: '10.0.0.3', port: 3389, username: 'admin', folder_id: null, tags: [], kind: 'rdp',
	auth_method: { type: 'Password' }, rdp: { resolution: '1920x1080', gateway_password: 'gw' } };

const names = { folder: (id) => (id === 'f1' ? 'Servers / Web' : undefined) };
const rows = compareSessions([a, b], tr, names);
const row = (k) => rows.find((r) => r.key === k);

check('ids and order are not compared', !row('id') && !row('order'));
check('name left to the headers', !row('name'));
check('first rows are kind, host', rows[0].key === 'kind' && rows[1].key === 'host');
check('port same', row('port') && !row('port').differs);
check('tags sorted so same', row('tags').cells[0].text === 'a, b' && !row('tags').differs);
check('folder shown by name', row('folder_id').cells[0].text === 'Servers / Web');
check('password is secret', row('auth_method.password').secret);
check('passwords differ while masked', row('auth_method.password').differs);
check('jump host only on one differs', row('jump_chain[0].host').differs && row('jump_chain[0].host').cells[1].text === null);
check('jump label', row('jump_chain[0].host').label === 'Jump host 1 › Host', row('jump_chain[0].host').label);
check('jump passphrase secret', row('jump_chain[0].auth_method.passphrase').secret);
check('custom field by name', row('custom_fields:Rack') && !row('custom_fields:Rack').differs);
check('hidden custom field secret', row('custom_fields:PIN').secret);
check('visible custom field not secret', !row('custom_fields:Rack').secret);
check('host keys counted', row('host_keys').cells[0].text === '1');
check('booleans as Yes/No', row('favorite').cells[0].text === 'No' && !row('favorite').differs);
check('auth type translated', row('auth_method.type').cells[0].text === 'Password');

const mixed = compareSessions([a, rdp], tr, names);
const m = (k) => mixed.find((r) => r.key === k);
check('kind defaults to SSH', m('kind').cells[0].text === 'SSH' && m('kind').cells[1].text === 'Remote desktop (RDP)');
check('rdp label', m('rdp.resolution').label === 'Desktop size');
check('gateway password secret', m('rdp.gateway_password').secret);
check('unset password row absent for none', sessionSettings(rdp, tr).has('auth_method.password') === false);
check('label of unknown nested', labelFor('telnet.enter_mode', tr) === 'Telnet › Enter mode', labelFor('telnet.enter_mode', tr));

const routed = { ...b, route: [{ type: 'wireguard', id: 'w1' }, { type: 'proxy', proxy_type: 'socks5', host: 'p.example.com', port: 1080, password: 'x' }, { type: 'ssh', session_id: 'a' }] };
const rr = compareSessions([routed], tr, { session: (id) => (id === 'a' ? 'web-1' : undefined), wireguard: () => 'Office' });
const r = (k) => rr.find((x) => x.key === k);
check('route wireguard step', r('route[0]').cells[0].text === 'WireGuard: Office');
check('route proxy step', r('route[1]').cells[0].text === 'SOCKS5 p.example.com:1080');
check('route proxy password secret', r('route[1].password').secret);
check('route ssh step', r('route[2]').cells[0].text === 'SSH: web-1');

// Saved passwords come as handles, one per session: equal ones are matched
// through the backend's groups, not by the handle text.
const h1 = `rcm-secret:${'1'.repeat(32)}`;
const h2 = `rcm-secret:${'2'.repeat(32)}`;
const h3 = `rcm-secret:${'3'.repeat(32)}`;
const ha = { ...a, auth_method: { type: 'Password', password: h1 }, jump_chain: null };
const hb = { ...b, auth_method: { type: 'Password', password: h2 }, route: [{ type: 'proxy', proxy_type: 'socks5', host: 'p.example.com', port: 1080, password: h3 }] };
check('handles found', JSON.stringify(handlesIn([ha, hb]).sort()) === JSON.stringify([h1, h2, h3]));
const pw = (list) => compareSessions(list, tr).find((x) => x.key === 'auth_method.password');
check('different handles differ', pw([ha, hb]).differs);
const same = new Map([[h1, h1], [h2, h1], [h3, h3]]);
const swapped = withSameHandles([ha, hb], same);
check('same secret, same row', !pw(swapped).differs && pw(swapped).cells[1].text === h1);
check('other fields kept', swapped[1].route[0].password === h3 && swapped[1].host === hb.host && swapped[1].tags.length === 2);
check('input untouched', hb.auth_method.password === h2);

console.log(failures ? `\n${failures} failed` : '\nAll passed');
process.exit(failures ? 1 : 0);
