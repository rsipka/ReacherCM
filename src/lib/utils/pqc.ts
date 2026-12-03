/**
 * Post-quantum key exchange in SSH.
 *
 * OpenSSH's hybrids join a post-quantum KEM (ML-KEM-768 since 9.9,
 * sntrup761 since 8.5) with X25519, so the session keys stay safe if either
 * holds. The draft's NIST variants join ML-KEM with ECDH P-256 or P-384. That protects what is recorded today against a quantum computer
 * later ("harvest now, decrypt later"). Host keys and login signatures are
 * still classical in every OpenSSH release, so a "post-quantum" connection
 * here means its key exchange, nothing more.
 */

/** Key exchange names that are post-quantum hybrids. */
export const PQ_KEX: readonly string[] = [
	'mlkem768x25519-sha256',
	'mlkem768nistp256-sha256',
	'mlkem1024nistp384-sha384',
	'sntrup761x25519-sha512',
	'sntrup761x25519-sha512@openssh.com'
];

/** The hybrids Reacher CM speaks, in the order the Post-quantum choice
 *  offers them (apply.rs `supported::kex` order). The NIST-curve ML-KEM
 *  hybrids (draft-ietf-sshm-mlkem-hybrid-kex) are not in the defaults. */
export const PQ_KEX_OFFERED: readonly string[] = PQ_KEX;

/** From draft-ietf-sshm-mlkem-hybrid-kex and in no OpenSSH release yet: the
 *  session editor marks them so nobody expects an OpenSSH server to have them. */
export const PQ_KEX_DRAFT: readonly string[] = ['mlkem768nistp256-sha256', 'mlkem1024nistp384-sha384'];

export function isDraftKex(name: string): boolean {
	return PQ_KEX_DRAFT.includes(name);
}

/** Whether a negotiated key exchange is post-quantum. */
export function isPqKex(name: string | null | undefined): boolean {
	return !!name && PQ_KEX.includes(name.trim().toLowerCase());
}

/** What a terminal bar shows for a connection's key exchange. */
export type PqMark = 'pq' | 'classical' | null;

/**
 * The mark for a negotiated key exchange under the `sshPqStatus` setting:
 * `null` when nothing is known yet or the setting hides it.
 */
export function pqMark(kex: string | null | undefined, setting: 'show' | 'warn' | 'off'): PqMark {
	if (!kex || setting === 'off') return null;
	if (isPqKex(kex)) return 'pq';
	return setting === 'warn' ? 'classical' : null;
}
