// Preferences must be able to cancel history without loading the vault reader.
const active = new Set<AbortController>();

export function trackHistoryRun(): AbortController {
	const controller = new AbortController();
	active.add(controller);
	controller.signal.addEventListener('abort', () => active.delete(controller), { once: true });
	return controller;
}

/** Invalidate captures and outstanding requests before a privacy change. */
export function cancelHistoryRuns(): void {
	for (const controller of active) controller.abort();
	active.clear();
}
