/**
 * `requirements.yml`: the roles and collections a project needs, so
 * `ansible-galaxy install -r requirements.yml` sets up another computer.
 * Edited as a YAML document, so comments and the rest of the file stay.
 */
import { Document, isMap, isScalar, isSeq, parseDocument, YAMLMap, YAMLSeq } from 'yaml';

export type RequirementKind = 'roles' | 'collections';

export const REQUIREMENTS_FILE = 'requirements.yml';

function names(seq: YAMLSeq): string[] {
	return seq.items.map((item) => {
		if (isScalar(item)) return String(item.value);
		if (isMap(item)) return String(item.get('name') ?? item.get('src') ?? '');
		return '';
	});
}

/** Whether `name` is listed under `kind`. */
export function hasRequirement(text: string, kind: RequirementKind, name: string): boolean {
	const doc = parseDocument(text);
	const seq = isMap(doc.contents) ? doc.contents.get(kind) : null;
	return isSeq(seq) && names(seq).some((n) => n.toLowerCase() === name.toLowerCase());
}

/**
 * The file with `name` added under `kind` (as `- name: x`), or unchanged
 * when it is already there. An empty or missing file starts fresh.
 * Throws when the file is not a YAML mapping.
 */
export function addRequirement(text: string, kind: RequirementKind, name: string): string {
	// A plain Document: its nodes are not limited to parsed ones.
	const doc: Document = parseDocument(text.trim() ? text : '---\n');
	if (doc.errors.length) throw new Error(doc.errors[0].message);
	if (doc.contents == null || (isScalar(doc.contents) && doc.contents.value == null)) doc.contents = new YAMLMap();
	if (!isMap(doc.contents)) throw new Error('requirements.yml is not a YAML mapping');
	let seq = doc.contents.get(kind);
	if (seq == null) {
		seq = new YAMLSeq();
		doc.contents.set(kind, seq);
	}
	if (!isSeq(seq)) throw new Error(`"${kind}" in requirements.yml is not a list`);
	if (names(seq).some((n) => n.toLowerCase() === name.toLowerCase())) return text;
	seq.add(doc.createNode({ name }));
	const out = doc.toString();
	return out.startsWith('---') ? out : `---\n${out}`;
}
