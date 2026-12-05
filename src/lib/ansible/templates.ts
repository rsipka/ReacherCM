/**
 * Starter playbooks for *New playbook…*: small, correct, and runnable as
 * they are against any inventory, so a new file is a working example to
 * change rather than a blank page.
 */

export type PlaybookTemplateId = 'blank' | 'ping' | 'update' | 'packages' | 'service';

export const PLAYBOOK_TEMPLATES: PlaybookTemplateId[] = ['blank', 'ping', 'update', 'packages', 'service'];

/** The playbook text. `name` is the play's name. */
export function playbookTemplate(id: PlaybookTemplateId, name: string): string {
	const play = name.trim() || 'My playbook';
	const q = JSON.stringify(play);
	switch (id) {
		case 'blank':
			return `---
- name: ${q}
  hosts: all
  tasks: []
`;
		case 'ping':
			return `---
- name: ${q}
  hosts: all
  gather_facts: false
  tasks:
    - name: Check that each host answers
      ansible.builtin.ping:
`;
		case 'update':
			return `---
- name: ${q}
  hosts: all
  become: true
  tasks:
    - name: Upgrade all packages (Debian, Ubuntu)
      ansible.builtin.apt:
        update_cache: true
        upgrade: dist
      when: ansible_facts['os_family'] == 'Debian'

    - name: Upgrade all packages (RHEL, Fedora, Rocky, Alma)
      ansible.builtin.dnf:
        name: "*"
        state: latest
      when: ansible_facts['os_family'] == 'RedHat'

    - name: Check whether a reboot is needed (Debian, Ubuntu)
      ansible.builtin.stat:
        path: /var/run/reboot-required
      register: reboot_required
      when: ansible_facts['os_family'] == 'Debian'

    - name: Report hosts that need a reboot
      ansible.builtin.debug:
        msg: "{{ inventory_hostname }} needs a reboot"
      when: reboot_required.stat.exists | default(false)
`;
		case 'packages':
			return `---
- name: ${q}
  hosts: all
  become: true
  vars:
    packages:
      - htop
      - curl
  tasks:
    - name: Install packages
      ansible.builtin.package:
        name: "{{ packages }}"
        state: present
`;
		case 'service':
			return `---
- name: ${q}
  hosts: all
  become: true
  vars:
    service_name: nginx
  tasks:
    - name: Make sure the service is running and starts at boot
      ansible.builtin.service:
        name: "{{ service_name }}"
        state: started
        enabled: true
`;
	}
}

/** `site` → `site.yml`; names already ending in .yml/.yaml are kept. */
export function playbookFileName(raw: string): string {
	const n = raw.trim().replace(/^\/+/, '');
	if (!n) return '';
	return /\.ya?ml$/i.test(n) ? n : `${n}.yml`;
}

/** A folder name for a repository: `https://host/org/repo.git` → `repo`. */
export function repoFolder(url: string): string {
	const last = url.trim().replace(/\/+$/, '').split(/[/:]/).pop() ?? '';
	return last.replace(/\.git$/i, '').replace(/[^A-Za-z0-9_.-]+/g, '-') || 'imported';
}
