/**
 * Features worth pointing at, and where to point.
 *
 * This is a curated list, not a changelog. An entry earns its place by being
 * something an existing user would not otherwise discover — a new sidebar
 * section, a new settings tab. Bug fixes and improvements to things people
 * already use do not belong here: a badge that is always lit stops meaning
 * anything, and then the one that matters gets ignored with the rest.
 *
 * **Remove entries once they are no longer new.** Roughly two releases is the
 * natural life of one. Nothing expires them automatically, because a version
 * comparison would guess wrong for anyone who skipped a release.
 *
 * A fresh install marks everything here as already seen. Someone meeting Reach
 * for the first time should not be told which parts of it are recent — all of
 * it is, and highlighting three arbitrary corners is noise.
 */

import { SHOW_COMMUNITY } from '#lib/brand.js';

/** Where a feature lives, so the right control can carry the indicator. */
export type FeatureSurface =
	| { kind: 'sidebar'; section: string }
	| { kind: 'settings'; tab: string };

export interface NewFeature {
	/** Stable. Changing it re-announces the feature to everyone. */
	id: string;
	/** The release it arrived in. Shown in the tooltip. */
	since: string;
	surface: FeatureSurface;
}

export const NEW_FEATURES: NewFeature[] = [
	{ id: 'ssh-keys', since: '26.12.1', surface: { kind: 'sidebar', section: 'sshkeys' } },
	{ id: 'local-servers', since: '26.11.1', surface: { kind: 'sidebar', section: 'servers' } },
	{ id: 'network-tools', since: '26.11.1', surface: { kind: 'sidebar', section: 'network' } },
	{ id: 'x11-server', since: '0.7.5', surface: { kind: 'settings', tab: 'sessions' } },
	{ id: 'containers-k8s', since: '0.7.4', surface: { kind: 'settings', tab: 'devops' } },
	{ id: 'devops', since: '0.6.8', surface: { kind: 'settings', tab: 'devops' } },
	{ id: 'vault', since: '0.5.4', surface: { kind: 'sidebar', section: 'vault' } },
	{ id: 'recipes', since: '0.5.2', surface: { kind: 'sidebar', section: 'recipes' } },
	{ id: 'mcp', since: '0.5.2', surface: { kind: 'settings', tab: 'ai' } },
	// Hidden with the rest of the community parts (SHOW_COMMUNITY in brand.ts).
	...(SHOW_COMMUNITY
		? [{ id: 'community', since: '0.5.2', surface: { kind: 'settings', tab: 'about' } } as NewFeature]
		: []),
	{ id: 'sharing', since: '0.5.2', surface: { kind: 'settings', tab: 'sharing' } }
];

/** Every id, for seeding a fresh install. */
export const NEW_FEATURE_IDS: string[] = NEW_FEATURES.map((f) => f.id);
