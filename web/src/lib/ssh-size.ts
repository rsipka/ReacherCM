import type { Terminal } from '@xterm/xterm';

/** A fit can change the grid while SSH is allocating the remote PTY. */
export async function openSizedShell(
	term: Pick<Terminal, 'cols' | 'rows' | 'onResize'>,
	open: (cols: number, rows: number) => Promise<unknown>,
	resize: (cols: number, rows: number) => void,
	closed: () => boolean
) {
	const { cols, rows } = term;
	await open(cols, rows);
	if (closed()) return;
	if (term.cols !== cols || term.rows !== rows) resize(term.cols, term.rows);
	term.onResize((size) => resize(size.cols, size.rows));
}
