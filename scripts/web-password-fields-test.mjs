import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'svelte/compiler';

function inputs(component) {
	const source = readFileSync(new URL(`../web/src/${component}.svelte`, import.meta.url), 'utf8');
	const fields = [];
	function visit(node) {
		if (!node || typeof node !== 'object') return;
		if (node.type === 'RegularElement' && node.name === 'input') fields.push(node.attributes);
		for (const child of Object.values(node)) visit(child);
	}
	visit(parse(source, { modern: true }).fragment);
	return fields;
}

const credentials = {
	App: ['password'], // Local vault unlock. Account sign-in redirects to Sync.
	UnlockKeys: ['passphrase'],
	SessionView: ['login.username', 'login.password', 'login.passphrase'],
	QuickConnect: ['username', 'password'],
	SessionEditor: ['username', 'password', 'proxyForm.username', 'proxyForm.password'],
	BulkEditor: ['username.value', 'password.value'],
	VaultPanel: ['cUser', 'cPassword', 'keyPassphrase'],
	S3View: ['secret']
};

for (const [component, names] of Object.entries(credentials)) {
	const fields = inputs(component);
	for (const name of names) {
		const field = fields.find(attrs => attrs.some(a => {
			if (a.type !== 'BindDirective' || a.name !== 'value') return false;
			const e = a.expression;
			return (e.type === 'MemberExpression' ? e.object.name + '.' + e.property.name : e.name) === name;
		}));
		assert(field?.some(a => a.name === 'data-1p-ignore'), `${component}: ${name} permits 1Password capture`);
		assert.equal(field.find(a => a.name === 'autocomplete')?.value[0]?.data, 'off');
	}
}
assert(!inputs('PrefsPanel').some(attrs => attrs.some(a => a.name === 'type' && a.value[0]?.data === 'password')));
console.log('Web credential fields and Preferences markup passed');
