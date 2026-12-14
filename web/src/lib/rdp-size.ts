// A fixed RDP size as the app reads it (src-tauri/src/rdp/options.rs,
// parse_resolution): width and height split by x, X or ×, spaces allowed,
// each 200 to 8192.

/** A saved fixed size ("1920x1080", "1280 X 720"), or null to follow the tab. */
export function fixedSize(resolution: unknown): { width: number; height: number } | null {
	if (typeof resolution !== 'string') return null;
	const m = /^\s*(\d+)\s*[xX×]\s*(\d+)\s*$/.exec(resolution);
	if (!m) return null;
	const width = Number(m[1]);
	const height = Number(m[2]);
	const ok = (n: number) => n >= 200 && n <= 8192;
	return ok(width) && ok(height) ? { width, height } : null;
}

/**
 * The resolution to save: the saved text as it was when the person left it
 * alone, otherwise the choice written the usual way ("1920x1080"), or null
 * to follow the tab.
 */
export function savedResolution(chosen: string, saved: unknown): string | null {
	if (typeof saved === 'string' && chosen === saved) return saved;
	const size = fixedSize(chosen);
	return size ? `${size.width}x${size.height}` : null;
}
