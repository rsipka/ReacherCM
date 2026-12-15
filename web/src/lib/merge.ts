// Changes made from an older copy of a vault, put onto the copy that is
// there now. A page edits what it read when the editor opened; meanwhile
// another device may have saved the same record. Writing the page's whole
// record would undo that device's change, so each change is compared field
// by field with the record it started from: what only the page changed is
// written, what only the other device changed is kept, and a field both
// changed differently is a conflict the person resolves.

/** One record as read: its category and its sealed-then-opened JSON. */
export interface RecordState {
	category: string;
	data: string | null;
}

/** One item to write; `data` null deletes it for good. */
export interface Change {
	id: string;
	name: string;
	category: string;
	data: string | null;
}

/** A change that cannot be put onto the current copy. */
export class ConflictError extends Error {
	readonly id: string;
	constructor(id: string) {
		super('conflict');
		this.id = id;
	}
}

/** JSON with object keys in one order, to compare values. */
function canonical(value: unknown): string {
	if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`;
	if (value && typeof value === 'object') {
		const keys = Object.keys(value as Record<string, unknown>)
			.filter((k) => (value as Record<string, unknown>)[k] !== undefined)
			.sort();
		return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical((value as Record<string, unknown>)[k])}`).join(',')}}`;
	}
	return JSON.stringify(value) ?? 'undefined';
}

const same = (a: unknown, b: unknown) => canonical(a) === canonical(b);

function parse(data: string | null): Record<string, unknown> | null {
	if (data == null) return null;
	try {
		const out = JSON.parse(data);
		return out && typeof out === 'object' && !Array.isArray(out) ? out : null;
	} catch {
		return null;
	}
}

/**
 * Merge `ours` (made from `base`) with `theirs` (made from `base` by
 * someone else), key by key. Null when a key was changed both ways.
 */
export function mergeFields(
	base: Record<string, unknown>,
	ours: Record<string, unknown>,
	theirs: Record<string, unknown>
): Record<string, unknown> | null {
	const out: Record<string, unknown> = {};
	for (const key of new Set([...Object.keys(base), ...Object.keys(ours), ...Object.keys(theirs)])) {
		const b = base[key];
		const o = ours[key];
		const t = theirs[key];
		let value: unknown;
		if (same(o, b)) value = t;
		else if (same(t, b) || same(o, t)) value = o;
		else return null;
		if (value !== undefined) out[key] = value;
	}
	return out;
}

/** The kind of a session or other record: what its fields mean. */
const KIND_KEYS = ['kind', 'type', 'protocol', 'connection_type'];

/**
 * `changes` as they go onto `current`, the records there now. `base` holds
 * the records as the page read them; a change for a record not in it is a
 * new one. Throws ConflictError when another device removed the record,
 * moved it to another category (to the Trash, say), changed what kind of
 * record it is, or changed a field the page changed too.
 */
export function rebase(
	changes: Change[],
	base: Map<string, RecordState>,
	current: Map<string, RecordState>
): Change[] {
	const mergedChanges = changes.map((change) => {
		const before = base.get(change.id);
		const now = current.get(change.id);
		if (!before) {
			// A new record: nobody else can have one under a fresh id.
			if (now && now.data != null) throw new ConflictError(change.id);
			return change;
		}
		if (!now || now.data == null) {
			// Deleted elsewhere: a delete here agrees; anything else would
			// bring it back.
			if (change.data == null) return change;
			throw new ConflictError(change.id);
		}
		if (now.category === before.category && now.data === before.data) return change;
		if (now.category !== before.category) throw new ConflictError(change.id);
		// Changed elsewhere since the page read it.
		if (change.data == null) throw new ConflictError(change.id);
		const b = parse(before.data);
		const o = parse(change.data);
		const t = parse(now.data);
		if (!b || !o || !t) throw new ConflictError(change.id);
		for (const key of KIND_KEYS) {
			if (!same(t[key], b[key]) && Object.keys(o).some((k) => !same(o[k], b[k]))) throw new ConflictError(change.id);
		}
		const merged = mergeFields(b, o, t);
		if (!merged) throw new ConflictError(change.id);
		return {
			...change,
			name: typeof merged.name === 'string' ? merged.name : change.name,
			data: JSON.stringify(merged)
		};
	});
	checkFolders(current, mergedChanges, 'folder', 'session');
	checkFolders(current, mergedChanges, 'custom:credential_folder', 'credential');
	return mergedChanges;
}

/**
 * A parent and its children are distinct records. Validate the final links
 * after each rebase, including a retry after a 412. Check only new links and
 * removed folders so unrelated edits can still repair a damaged vault.
 */
function checkFolders(current: Map<string, RecordState>, changes: Change[], folder: string, item: string) {
	const removed = new Set<string>();
	const moved = new Map<string, string>();
	const overrides = new Map<string, Change>();
	const folderId = (id: string, data: Record<string, unknown>) =>
		typeof data.id === 'string' ? data.id : id.replace(/^__[a-z_]+?___/, '');

	for (const change of changes) {
		const old = current.get(change.id);
		if (old?.category !== folder && change.category !== folder && change.category !== item && old?.category !== item) continue;
		overrides.set(change.id, change);
		const before = old && parse(old.data);
		const after = parse(change.data);
		if (before && old?.category === folder && (!after || change.category !== folder)) {
			removed.add(folderId(change.id, before));
		}
		if (!after || (change.category !== folder && change.category !== item)) continue;
		const key = change.category === folder ? 'parent_id' : 'folder_id';
		const parent = after[key];
		if (typeof parent === 'string' && parent && (old?.category !== change.category || before?.[key] !== parent)) {
			moved.set(change.id, parent);
		}
	}
	if (!removed.size && !moved.size) return;

	const parents = new Map<string, string | null>();
	function inspect(id: string, record: RecordState) {
		if (record.category !== folder && !(removed.size && record.category === item)) return;
		const data = parse(record.data);
		if (!data) return;
		const parent = record.category === folder ? data.parent_id : data.folder_id;
		if (typeof parent === 'string' && removed.has(parent)) throw new ConflictError(id);
		if (record.category === folder) parents.set(folderId(id, data), typeof parent === 'string' ? parent : null);
	}
	for (const [id, record] of current) if (!overrides.has(id)) inspect(id, record);
	for (const [id, record] of overrides) inspect(id, record);
	for (const [id, destination] of moved) {
		const seen = new Set<string>();
		let parent: string | null = destination;
		while (parent) {
			if (!parents.has(parent) || seen.has(parent)) throw new ConflictError(id);
			seen.add(parent);
			parent = parents.get(parent) ?? null;
		}
	}
}
