// Telnet EOF and an SSH channel closed without an exit status are ambiguous.
export function terminalExit(kind: string, status: unknown, closeTabOnExit: boolean) {
	if (kind !== 'ssh' || status !== 0) return 'disconnected';
	return closeTabOnExit ? 'close' : 'ended';
}
