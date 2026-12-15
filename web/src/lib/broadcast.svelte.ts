// Typing into several terminals at once, as the app's broadcast input
// (src/lib/state/broadcast.svelte.ts): the tabs chosen, and sending to them.
// The rules are the app's own (#lib/terminal/broadcast). Nothing is saved:
// a broadcast lasts while its tabs are open.

import * as rules from '#lib/terminal/broadcast.js';

/** What a terminal tab offers the broadcast: typed input and key row bytes. */
export interface BroadcastInput {
	/** As if typed into its terminal (its own Backspace and key row state apply). */
	typed(data: string): void;
	/** Bytes from the key row, as they are. */
	key(seq: string): void;
	/** Pasted text, for the terminal to encode for its own paste mode. */
	paste(text: string): void;
}

const state = $state<{ chosen: string[]; terminals: string[] }>({ chosen: [], terminals: [] });
const inputs = new Map<string, BroadcastInput>();

/** A terminal is open in tab `id` (or gone, with null). */
export function registerTerminal(id: string, input: BroadcastInput | null): void {
	if (input) {
		inputs.set(id, input);
		if (!state.terminals.includes(id)) state.terminals.push(id);
	} else {
		inputs.delete(id);
		state.terminals = state.terminals.filter((x) => x !== id);
	}
}

/** The chosen terminals still open. */
export function broadcastTargets(): string[] {
	return rules.live(state.chosen, state.terminals);
}

/** Typing in a chosen terminal reaches another one. */
export function isBroadcasting(): boolean {
	return rules.isOn(state.chosen, state.terminals);
}

export function canBroadcast(id: string): boolean {
	return state.terminals.includes(id);
}

export function toggleBroadcast(id: string): void {
	if (!canBroadcast(id)) return;
	state.chosen = rules.toggle(broadcastTargets(), id);
}

/** Every open terminal. */
export function broadcastToAll(): void {
	state.chosen = rules.add(broadcastTargets(), state.terminals);
}

export function stopBroadcast(): void {
	state.chosen = [];
}

/** Input typed into `source` (already sent there) goes to the other chosen terminals. */
export function broadcastTyped(source: string, data: string): void {
	for (const id of rules.recipients(state.chosen, source, state.terminals)) inputs.get(id)?.typed(data);
}

export function broadcastKey(source: string, seq: string): void {
	for (const id of rules.recipients(state.chosen, source, state.terminals)) inputs.get(id)?.key(seq);
}

/** Text pasted into `source` (not its encoded form: paste modes differ). */
export function broadcastPaste(source: string, text: string): void {
	for (const id of rules.recipients(state.chosen, source, state.terminals)) inputs.get(id)?.paste(text);
}

/** How many terminals are open (for "Broadcast to all"). */
export function terminalCount(): number {
	return state.terminals.length;
}
