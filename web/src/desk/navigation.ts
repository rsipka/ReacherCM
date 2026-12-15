// `#lib/state/navigation.svelte.js` in the web app: the Kubernetes page asks
// whether another tab already shows a cluster. Each of the web app's tabs
// opens its own cluster (App.svelte), so none does.
export function otherTabShowing(_tool: string, _id: string, _except?: string): undefined {
	return undefined;
}
