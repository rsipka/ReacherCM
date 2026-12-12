/**
 * Where the Reach community lives: Reach's Discord and its author's GitHub
 * Sponsors. Reacher CM hides both (SHOW_COMMUNITY / SHOW_SPONSOR in brand.ts);
 * they are kept so the original project can still be credited and linked.
 */

export const COMMUNITY = {
	/** Permanent invite, unlimited uses. Public by design. */
	discordInvite: 'https://discord.gg/CSbEybvDVV',
	/** Shown in the UI instead of the raw URL. */
	discordLabel: 'discord.gg/CSbEybvDVV',
	/** GitHub Sponsors. Free software, funded by the people who use it. */
	sponsorUrl: 'https://github.com/sponsors/alexandrosnt',
	sponsorLabel: 'github.com/sponsors/alexandrosnt'
} as const;
