import assert from 'node:assert/strict';
import test from 'node:test';
import {
	parseIni, writeIni, parseYamlInventory, writeYamlInventory, shlexSplit, iniQuote, validate, setHostGroups,
	renameGroup, mergeLegacy, emptyInventory, groupsOfHost, hasComments,
} from '../src/lib/ansible/inventory.ts';

const INI = `# comment
lonely ansible_host=10.0.0.9

[web]
web1 ansible_host=10.0.0.1 ansible_port=2222
web2 ansible_host=10.0.0.2 ansible_ssh_common_args="-o ProxyJump=admin@bastion.example.com"

[db]
db1 ansible_user=postgres
web1

[prod:children]
web
db

[prod:vars]
env=production
motd="hello world"

[all:vars]
ansible_python_interpreter=/usr/bin/python3
`;

test('INI reads hosts, groups, children and variables', () => {
	const inv = parseIni(INI);
	assert.deepEqual(inv.hosts.map((h) => h.name), ['lonely', 'web1', 'web2', 'db1']);
	assert.equal(inv.hosts[2].vars.ansible_ssh_common_args, '-o ProxyJump=admin@bastion.example.com');
	assert.deepEqual(groupsOfHost(inv, 'web1'), ['web', 'db']);
	const prod = inv.groups.find((g) => g.name === 'prod');
	assert.deepEqual(prod.children, ['web', 'db']);
	assert.equal(prod.vars.motd, 'hello world');
	assert.equal(inv.groups.find((g) => g.name === 'all').vars.ansible_python_interpreter, '/usr/bin/python3');
});

test('INI round trip keeps the same inventory and quotes values with spaces', () => {
	const inv = parseIni(INI);
	const text = writeIni(inv);
	assert.match(text, /ansible_ssh_common_args="-o ProxyJump=admin@bastion\.example\.com"/);
	assert.match(text, /^lonely ansible_host=10\.0\.0\.9$/m);
	assert.deepEqual(parseIni(text), inv);
});

test('YAML round trip, and INI to YAML keeps the meaning', () => {
	const inv = parseIni(INI);
	const yaml = writeYamlInventory(inv);
	const back = parseYamlInventory(yaml);
	assert.deepEqual(back.hosts.map((h) => h.name).sort(), inv.hosts.map((h) => h.name).sort());
	assert.equal(back.hosts.find((h) => h.name === 'web1').vars.ansible_port, '2222');
	assert.deepEqual(groupsOfHost(back, 'web1').sort(), ['db', 'web']);
	assert.deepEqual(back.groups.find((g) => g.name === 'prod').children, ['web', 'db']);
	assert.equal(back.groups.find((g) => g.name === 'all').vars.ansible_python_interpreter, '/usr/bin/python3');
	assert.deepEqual(parseYamlInventory(writeYamlInventory(back)), back);
});

test('YAML reads nested groups and typed values', () => {
	const inv = parseYamlInventory(`
all:
  vars:
    ntp: pool.example.com
  children:
    web:
      hosts:
        w1:
          ansible_port: 22
          tags: [a, b]
          flag: "yes"
      children:
        edge:
          hosts:
            e1:
`);
	const w1 = inv.hosts.find((h) => h.name === 'w1');
	assert.equal(w1.vars.ansible_port, '22');
	assert.equal(w1.vars.tags, '[ a, b ]');
	assert.equal(w1.vars.flag, '"yes"');
	assert.deepEqual(inv.groups.find((g) => g.name === 'web').children, ['edge']);
	assert.deepEqual(groupsOfHost(inv, 'e1'), ['edge']);
	const out = writeYamlInventory(inv);
	assert.match(out, /ansible_port: 22\n/);
	assert.match(out, /flag: "yes"\n/);
});

test('shlex and quoting', () => {
	assert.deepEqual(shlexSplit(`h a=1 b="x y" c='q' # note`), ['h', 'a=1', 'b=x y', 'c=q']);
	assert.equal(iniQuote('plain'), 'plain');
	assert.equal(iniQuote('a b'), '"a b"');
	assert.equal(iniQuote(''), '""');
	assert.equal(iniQuote('say "hi"'), '"say \\"hi\\""');
});

test('validation finds what Ansible would refuse', () => {
	const inv = emptyInventory();
	inv.hosts.push({ name: 'a', vars: {} }, { name: 'a', vars: {} }, { name: '', vars: { 'bad-key': '1' } });
	inv.groups.push({ name: '1bad', hosts: [], children: ['nope'], vars: {} });
	inv.groups.push({ name: 'x', hosts: [], children: ['y'], vars: {} }, { name: 'y', hosts: [], children: ['x'], vars: {} });
	const kinds = validate(inv).map((p) => p.kind).sort();
	assert.deepEqual(kinds, ['child_cycle', 'child_cycle', 'child_missing', 'group_bad', 'host_dup', 'host_empty', 'var_bad']);
});

test('group membership and renames', () => {
	const inv = parseIni(INI);
	setHostGroups(inv, 'web1', ['web', 'new_one']);
	assert.deepEqual(groupsOfHost(inv, 'web1'), ['web', 'new_one']);
	renameGroup(inv, 'web', 'frontend');
	assert.deepEqual(inv.groups.find((g) => g.name === 'prod').children, ['frontend', 'db']);
});

test('hosts kept by earlier versions merge into a file', () => {
	const inv = mergeLegacy(emptyInventory(), [
		{ name: 'h1', ansibleHost: '10.0.0.5', ansiblePort: 22, ansibleUser: 'admin', groups: ['g'], variables: { x: '1' } },
	], [{ name: 'g', variables: { v: 'w' }, children: [] }]);
	assert.equal(writeIni(inv), 'h1 ansible_host=10.0.0.5 ansible_port=22 ansible_user=admin x=1\n'.replace(/^/, '[g]\n') + '\n[g:vars]\nv=w\n');
});

test('comments are noticed', () => {
	assert.equal(hasComments(INI), true);
	assert.equal(hasComments('---\nall: {}\n'), false);
});

test('inventories and playbooks are told apart by the usual layouts', async () => {
	const { isInventoryFile, isPlaybookFile } = await import('../src/lib/ansible/files.ts');
	for (const f of ['hosts', 'inventory.ini', 'inventory.yml', 'hosts.yaml', 'inventories/prod/hosts.yml', 'inventories/prod/hosts', 'staging.ini'])
		assert.equal(isInventoryFile(f), true, f);
	for (const f of ['ansible.cfg', 'site.yml', 'group_vars/all.yml', 'roles/r/tasks/main.yml', 'group_vars/hosts'])
		assert.equal(isInventoryFile(f), false, f);
	for (const f of ['site.yml', 'playbooks/deploy.yaml', 'webservers.yml'])
		assert.equal(isPlaybookFile(f), true, f);
	for (const f of ['requirements.yml', 'inventory.yml', 'roles/r/tasks/main.yml', 'group_vars/all.yml', 'collections/requirements.yml', 'inventories/prod/group_vars/all.yml'])
		assert.equal(isPlaybookFile(f), false, f);
});

test('line diff marks what was removed and added', async () => {
	const { diffLines, foldContext } = await import('../src/lib/ansible/diff.ts');
	const d = diffLines('a\nb\nc\nd\n', 'a\nB\nc\nd\ne\n');
	assert.deepEqual(d.map((l) => `${l.kind}:${l.text}`), ['same:a', 'del:b', 'add:B', 'same:c', 'same:d', 'add:e']);
	assert.deepEqual(diffLines(null, 'x\n'), [{ kind: 'add', text: 'x' }]);
	const many = Array.from({ length: 20 }, (_, i) => `l${i}`).join('\n');
	const f = foldContext(diffLines(many, many.replace('l10', 'L10')), 2);
	assert.deepEqual(f.map((l) => l.kind), ['fold', 'same', 'same', 'del', 'add', 'same', 'same', 'fold']);
});
