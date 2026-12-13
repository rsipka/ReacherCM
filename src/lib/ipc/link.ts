import { invoke } from '@tauri-apps/api/core';

/** A Reacher Link agent the signed-in Sync account may use. */
export interface LinkAgent {
	id: string;
	name: string;
	organizationName: string;
	/** "host": only its own machine; "gateway": machines on its network. */
	mode: string;
	/** The agent's rules, one per line. */
	allow: string;
	online: boolean;
}

export interface LinkAgents {
	/** The Sync server the account is signed in to. */
	server: string;
	agents: LinkAgent[];
}

/** The agents the signed-in Sync account may use; null when signed out. */
export function linkAgents(): Promise<LinkAgents | null> {
	return invoke<LinkAgents | null>('link_agents');
}
