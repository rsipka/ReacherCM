/**
 * Which of a project's files are inventories and which are playbooks, by
 * the layouts Ansible's own docs use: `inventory.ini`, `hosts`,
 * `inventories/prod/hosts.yml`, `playbooks/site.yml`.
 */

const NOT_PLAYBOOK_DIRS = /(^|\/)(roles|group_vars|host_vars|collections|tasks|handlers|vars|defaults|meta|templates|files|molecule|inventor(y|ies))\//;
const NOT_PLAYBOOK_NAMES = /^(requirements|galaxy|ansible-navigator|\.?ansible-lint|\.?yamllint|docker-compose|compose|execution-environment)\.ya?ml$/i;

function base(path: string): string {
	return path.slice(path.lastIndexOf('/') + 1);
}

export function isInventoryFile(path: string): boolean {
	const name = base(path).toLowerCase();
	if (/(^|\/)(group_vars|host_vars|roles)\//.test(path)) return false;
	if (name === 'hosts' || name === 'inventory') return true;
	if (/\.ini$/.test(name)) return true;
	if (/\.ya?ml$/.test(name)) {
		return /^(hosts|inventory)([._-].*)?\.ya?ml$/.test(name) || /(^|\/)inventor(y|ies)\//.test(path);
	}
	return false;
}

export function isPlaybookFile(path: string): boolean {
	const name = base(path);
	if (!/\.ya?ml$/i.test(name)) return false;
	if (NOT_PLAYBOOK_NAMES.test(name) || isInventoryFile(path)) return false;
	return !NOT_PLAYBOOK_DIRS.test(path);
}
