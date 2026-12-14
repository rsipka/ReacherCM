/**
 * The choices the session editor and the bulk editor offer for an RDP
 * session's display, keyboard and idle settings.
 */

import { t } from '#lib/state/i18n.svelte.js';

export { RDP_INTERVALS, RDP_KEYBOARDS, RDP_RESOLUTIONS, RDP_SCALES } from './rdp-lists.js';

/** "Every 30 s", "Every 4 min". */
export const rdpIntervalLabel = (secs: string): string =>
	Number(secs) < 120 ? t('session.rdp_interval_secs', { count: secs }) : t('session.rdp_interval_mins', { count: String(Number(secs) / 60) });
