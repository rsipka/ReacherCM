/**
 * Post-quantum key exchange on the server an SSH tab is connected to
 * (src-tauri/src/ssh/pq_server.rs). Each call runs over that open connection.
 */
import { invoke } from '@tauri-apps/api/core';

export type PqBlocker = 'no_shell' | 'not_debian' | 'no_sshd' | 'no_pq_support' | 'no_drop_in_dir' | 'no_root';
export type PqServerState = 'pq_only' | 'pq_offered' | 'classical' | 'unknown';

export interface PqServerReport {
	osId: string | null;
	osVersion: string | null;
	debianLike: boolean;
	openssh: string | null;
	root: boolean;
	sudo: boolean;
	/** The post-quantum hybrids this OpenSSH knows. */
	pqSupported: string[];
	/** KexAlgorithms in force (`sshd -T`), when it could be read. */
	effective: string[] | null;
	state: PqServerState;
	/** The drop-in from an earlier change, as it is now. */
	ours: string | null;
	/** Files that set KexAlgorithms; the first one sshd reads wins. */
	setIn: string[];
	/** The drop-in that would be written. */
	proposed: string | null;
	proposedKex: string | null;
	blockers: PqBlocker[];
}

export interface PqStepResult {
	ok: boolean;
	/** How sshd was reloaded, or the failure (`test`, `override`, `blocked_no_root`, ...). */
	code: string;
	detail: string;
}

export interface PqVerifyResult {
	ran: boolean;
	classicalRefused: boolean;
	pqAccepted: boolean;
	detail: string;
}

/** The file a change writes (pq_server.rs `DROP_IN`). */
export const PQ_DROP_IN = '/etc/ssh/sshd_config.d/00-reachercm-pq.conf';

export const sshPqServerCheck = (connectionId: string) => invoke<PqServerReport>('ssh_pq_server_check', { connectionId });
export const sshPqServerApply = (connectionId: string) => invoke<PqStepResult>('ssh_pq_server_apply', { connectionId });
export const sshPqServerVerify = (connectionId: string) => invoke<PqVerifyResult>('ssh_pq_server_verify', { connectionId });
export const sshPqServerRevert = (connectionId: string) => invoke<PqStepResult>('ssh_pq_server_revert', { connectionId });
export const sshPqServerKeep = (connectionId: string) => invoke<PqStepResult>('ssh_pq_server_keep', { connectionId });

/** The same change as shell commands, for a server where the app may not
 *  use sudo (a password is needed): to paste in the terminal. */
export function manualCommands(proposed: string): string {
	return [
		`sudo tee ${PQ_DROP_IN} >/dev/null <<'EOF'`,
		proposed.trimEnd(),
		'EOF',
		'sudo sshd -t && sudo sshd -T | grep -i "^kexalgorithms" && sudo systemctl reload ssh',
		'# Keep this session open and check a new login before you close it.',
		`# Undo: sudo rm ${PQ_DROP_IN} && sudo systemctl reload ssh`
	].join('\n');
}
