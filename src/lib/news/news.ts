/**
 * Which items of the project's news (news.json in the ReacherCM-Registry
 * repository, read by src-tauri/src/news.rs) this device shows, and in which
 * language. Kept free of Svelte and Tauri so scripts/news-test.mjs can run it.
 */

export interface NewsTranslation {
	title?: string | null;
	body?: string | null;
}

export interface NewsItem {
	id: string;
	/** Posted on, YYYY-MM-DD. Not shown before that day. */
	date: string;
	title: string;
	body: string;
	link?: string;
	linkLabel?: string;
	/** Last day shown, YYYY-MM-DD; without it {@link DEFAULT_DAYS} after `date`. */
	until?: string;
	minVersion?: string;
	maxVersion?: string;
	platforms?: string[];
	translations?: Record<string, NewsTranslation>;
}

export interface NewsFeed {
	platform: string;
	items: NewsItem[];
}

/** An item without `until` is shown for this many days after it is posted. */
export const DEFAULT_DAYS = 30;
/** Ids kept as shown; older ones have long expired. */
export const SEEN_LIMIT = 200;

/** Today as YYYY-MM-DD in local time, as the dates in news.json are written. */
export function today(now: Date = new Date()): string {
	const p = (n: number) => String(n).padStart(2, '0');
	return `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`;
}

function addDays(date: string, days: number): string {
	const [y, m, d] = date.split('-').map(Number);
	const t = new Date(Date.UTC(y, m - 1, d + days));
	return t.toISOString().slice(0, 10);
}

/** The last day the item is shown. */
export function lastDay(item: NewsItem): string {
	return item.until ?? addDays(item.date, DEFAULT_DAYS);
}

/**
 * Compare app versions: YY.M.N, with an optional -dev.K (or other) tag that
 * sorts before its own release. Tag parts compare as numbers where both are
 * numbers, so dev.10 comes after dev.9.
 */
export function compareVersions(a: string, b: string): number {
	const split = (v: string) => {
		const [core, ...rest] = v.trim().replace(/^v/, '').split('+')[0].split('-');
		return { nums: core.split('.').map((n) => Number.parseInt(n, 10) || 0), pre: rest.join('-') };
	};
	const va = split(a);
	const vb = split(b);
	for (let i = 0; i < Math.max(va.nums.length, vb.nums.length); i++) {
		const d = (va.nums[i] ?? 0) - (vb.nums[i] ?? 0);
		if (d !== 0) return Math.sign(d);
	}
	if (va.pre === vb.pre) return 0;
	if (va.pre === '') return 1;
	if (vb.pre === '') return -1;
	const pa = va.pre.split('.');
	const pb = vb.pre.split('.');
	for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
		if (pa[i] === undefined) return -1;
		if (pb[i] === undefined) return 1;
		const na = /^\d+$/.test(pa[i]) ? Number(pa[i]) : NaN;
		const nb = /^\d+$/.test(pb[i]) ? Number(pb[i]) : NaN;
		const d = !Number.isNaN(na) && !Number.isNaN(nb) ? na - nb : pa[i] < pb[i] ? -1 : pa[i] > pb[i] ? 1 : 0;
		if (d !== 0) return Math.sign(d);
	}
	return 0;
}

export interface NewsContext {
	/** YYYY-MM-DD, see {@link today}. */
	day: string;
	version: string;
	platform: string;
}

/** The items that apply to this device today, newest first. */
export function currentNews(items: NewsItem[], ctx: NewsContext): NewsItem[] {
	return items
		.filter((item) => item.date <= ctx.day && ctx.day <= lastDay(item))
		.filter((item) => !item.platforms?.length || item.platforms.includes(ctx.platform))
		.filter((item) => !item.minVersion || compareVersions(ctx.version, item.minVersion) >= 0)
		.filter((item) => !item.maxVersion || compareVersions(ctx.version, item.maxVersion) <= 0)
		.sort((a, b) => (a.date === b.date ? 0 : a.date < b.date ? 1 : -1));
}

/** The current items this device has not shown yet. */
export function unseenNews(items: NewsItem[], ctx: NewsContext, seen: readonly string[]): NewsItem[] {
	return currentNews(items, ctx).filter((item) => !seen.includes(item.id));
}

/** The seen list after showing `shown`: newest last, capped. */
export function markSeen(seen: readonly string[], shown: readonly string[]): string[] {
	const next = [...seen.filter((id) => !shown.includes(id)), ...shown];
	return next.slice(-SEEN_LIMIT);
}

/** Title and body in the app's language when the item has them (cs-CZ falls
 *  back to cs), else as posted. */
export function localized(item: NewsItem, locale: string): { title: string; body: string } {
	const tr = item.translations?.[locale] ?? item.translations?.[locale.split('-')[0]];
	return {
		title: tr?.title?.trim() ? tr.title : item.title,
		body: tr?.body?.trim() ? tr.body : (item.body ?? '')
	};
}
