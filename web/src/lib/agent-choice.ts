import type { Plan } from './route';
import type { Agent } from './ssh';

/** A saved route takes precedence. Replacing WireGuard always needs a choice. */
export function automaticAgent(plan: Pick<Plan, 'agent' | 'wireguardSkipped'>, agents: Agent[], mode: 'initial' | 'refresh') {
	if (mode === 'refresh' || plan.wireguardSkipped) return;
	if (plan.agent) return agents.find(agent => agent.id === plan.agent?.id && agent.online);
	if (agents.length === 1 && agents[0].online) return agents[0];
}
