/**
 * A line diff of two texts, for showing what changed in a file between this
 * folder and the vault. Longest common subsequence; files over the size
 * where that gets slow are shown as removed and added whole.
 */

export type DiffLine = { kind: 'same' | 'add' | 'del'; text: string };

const MAX_CELLS = 4_000_000;

function lines(text: string | null): string[] {
	if (text === null || text === '') return [];
	const l = text.split('\n');
	if (l[l.length - 1] === '') l.pop();
	return l;
}

/** `from` is the old side (shown as removed), `to` the new side (added). */
export function diffLines(from: string | null, to: string | null): DiffLine[] {
	const a = lines(from);
	const b = lines(to);
	// Common head and tail first: most edits are small.
	let start = 0;
	while (start < a.length && start < b.length && a[start] === b[start]) start++;
	let endA = a.length;
	let endB = b.length;
	while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
		endA--;
		endB--;
	}
	const head = a.slice(0, start).map((text) => ({ kind: 'same' as const, text }));
	const tail = a.slice(endA).map((text) => ({ kind: 'same' as const, text }));
	const ma = a.slice(start, endA);
	const mb = b.slice(start, endB);
	let middle: DiffLine[];
	if (ma.length * mb.length > MAX_CELLS) {
		middle = [...ma.map((text) => ({ kind: 'del' as const, text })), ...mb.map((text) => ({ kind: 'add' as const, text }))];
	} else {
		const n = ma.length;
		const m = mb.length;
		const dp: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
		for (let i = n - 1; i >= 0; i--) {
			for (let j = m - 1; j >= 0; j--) {
				dp[i][j] = ma[i] === mb[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
			}
		}
		middle = [];
		let i = 0;
		let j = 0;
		while (i < n && j < m) {
			if (ma[i] === mb[j]) {
				middle.push({ kind: 'same', text: ma[i] });
				i++;
				j++;
			} else if (dp[i + 1][j] >= dp[i][j + 1]) {
				middle.push({ kind: 'del', text: ma[i++] });
			} else {
				middle.push({ kind: 'add', text: mb[j++] });
			}
		}
		while (i < n) middle.push({ kind: 'del', text: ma[i++] });
		while (j < m) middle.push({ kind: 'add', text: mb[j++] });
	}
	return [...head, ...middle, ...tail];
}

/** Unchanged runs longer than `context` lines on each side are folded into one marker. */
export function foldContext(diff: DiffLine[], context = 3): Array<DiffLine | { kind: 'fold'; count: number }> {
	const out: Array<DiffLine | { kind: 'fold'; count: number }> = [];
	let i = 0;
	while (i < diff.length) {
		if (diff[i].kind !== 'same') {
			out.push(diff[i++]);
			continue;
		}
		let j = i;
		while (j < diff.length && diff[j].kind === 'same') j++;
		const run = diff.slice(i, j);
		const keepHead = i === 0 ? 0 : context;
		const keepTail = j === diff.length ? 0 : context;
		if (run.length > keepHead + keepTail + 1) {
			out.push(...run.slice(0, keepHead), { kind: 'fold', count: run.length - keepHead - keepTail }, ...run.slice(run.length - keepTail));
		} else {
			out.push(...run);
		}
		i = j;
	}
	return out;
}
