/** A pin is a key reference, not a local agent socket or private key. */
export interface AgentKeyRef {
	immurok: boolean;
	fingerprint: string;
}

const prefix = '@reacher-agent:';

export function isAgentKeyRef(id: unknown): boolean {
	return typeof id === 'string' && id.startsWith(prefix);
}

export function parseAgentKeyRef(id: unknown): AgentKeyRef | null {
	if (typeof id !== 'string') return null;
	const match = /^@reacher-agent:(immurok|system):(SHA256:[A-Za-z0-9+/]{43})$/.exec(id);
	return match ? { immurok: match[1] === 'immurok', fingerprint: match[2] } : null;
}

export function agentKeyRef(pin: AgentKeyRef): string {
	return `${prefix}${pin.immurok ? 'immurok' : 'system'}:${pin.fingerprint}`;
}
