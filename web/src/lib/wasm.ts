// The vault reader (src-tauri/crates/vault-reader) built as WebAssembly by
// `npm run web:wasm`. Keys stay in its memory; JavaScript holds handles.
import init, { ApprovalRequest, WebIdentity } from '../wasm/reachercm_vault_reader.js';
import type { WebHistoryKey } from '../wasm/reachercm_vault_reader.js';

let ready: Promise<unknown> | null = null;

export async function reader() {
	ready ??= init();
	await ready;
	return { ApprovalRequest, WebIdentity };
}

export type { ApprovalRequest, WebHistoryKey, WebIdentity };

/** The code in an error the reader threw (`wrong_password`, `not_member`...). */
export function readerError(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}
