export type OtpAccount = { name: string; service: string; index: number | null };
export type OtpChoice = { id: string; account: OtpAccount };
export type OtpChoices = { scope: string | null; accounts: OtpChoice[] };

// Device-local hint only. The backend supplies both opaque identifiers.
// Never store a label, code or reusable credential here.
const prefix = 'ssh.immurok.otp.v1.';

export function readPreferred(scope: string | null): string | null {
	if (!scope) return null;
	try {
		return localStorage.getItem(prefix + scope);
	} catch {
		return null;
	}
}

export function savePreferred(scope: string | null, id: string | null): boolean {
	if (!scope) return false;
	try {
		if (id) localStorage.setItem(prefix + scope, id);
		else localStorage.removeItem(prefix + scope);
		return true;
	} catch {
		return false;
	}
}

export function preferredFirst(accounts: OtpChoice[], id: string | null): OtpChoice[] {
	const match = accounts.findIndex((choice) => choice.id === id);
	if (match <= 0) return accounts;
	return [accounts[match], ...accounts.slice(0, match), ...accounts.slice(match + 1)];
}
