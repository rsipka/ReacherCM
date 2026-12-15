// H.264 for the RDP graphics pipeline, decoded by the browser (WebCodecs).
// The WebAssembly side (src-tauri/crates/web-ssh/src/rdp/gfx.rs) asks for
// one picture at a time, per surface, and gets its YUV 4:2:0 planes back:
// IronRDP turns them into colours the way MS-RDPEGFX says (and puts the two
// views of AVC444 together), exactly as the app does with its own decoder.

/** The planes of one picture. */
export interface Planes {
	width: number;
	height: number;
	y: Uint8Array;
	u: Uint8Array;
	v: Uint8Array;
	yStride: number;
	uvStride: number;
}

/** What the WebAssembly side calls. */
export interface H264 {
	decode(surface: number, data: Uint8Array): Promise<Planes | null>;
	/** End a surface's stream (-1: every surface's). */
	reset(surface: number): void;
}

/** How long a picture may take before it counts as lost. */
const TIMEOUT_MS = 2000;

/** Whether this browser decodes H.264 itself. */
export async function h264Supported(): Promise<boolean> {
	if (typeof VideoDecoder === 'undefined' || !globalThis.isSecureContext) return false;
	try {
		const { supported } = await VideoDecoder.isConfigSupported({ codec: 'avc1.42E01F', hardwareAcceleration: 'prefer-software' });
		return !!supported;
	} catch {
		return false;
	}
}

/** The NAL units of an Annex B stream (start codes 00 00 01 / 00 00 00 01). */
export function nalUnits(data: Uint8Array): Uint8Array[] {
	const starts: { at: number; len: number }[] = [];
	for (let i = 0; i + 2 < data.length; i++) {
		if (data[i] === 0 && data[i + 1] === 0) {
			if (data[i + 2] === 1) {
				starts.push({ at: i, len: 3 });
				i += 2;
			} else if (data[i + 2] === 0 && data[i + 3] === 1) {
				starts.push({ at: i, len: 4 });
				i += 3;
			}
		}
	}
	return starts.map((s, n) => data.subarray(s.at + s.len, n + 1 < starts.length ? starts[n + 1].at : data.length));
}

/**
 * The stream as Annex B: what MS-RDPEGFX specifies and servers send, but
 * some send each NAL unit after a 4-byte length instead.
 */
export function annexB(data: Uint8Array): Uint8Array {
	const startCode = data.length > 4 && data[0] === 0 && data[1] === 0 && (data[2] === 1 || (data[2] === 0 && data[3] === 1));
	if (startCode) return data;
	const parts: Uint8Array[] = [];
	let size = 0;
	for (let at = 0; at + 4 <= data.length; ) {
		const len = ((data[at] << 24) | (data[at + 1] << 16) | (data[at + 2] << 8) | data[at + 3]) >>> 0;
		at += 4;
		if (len === 0 || at + len > data.length) return data;
		parts.push(data.subarray(at, at + len));
		size += 4 + len;
		at += len;
	}
	const out = new Uint8Array(size);
	let at = 0;
	for (const part of parts) {
		out.set([0, 0, 0, 1], at);
		out.set(part, at + 4);
		at += 4 + part.length;
	}
	return out;
}

/** Whether the picture can start a stream (an IDR slice), and its codec
 *  string from the sequence parameters when it has them. */
export function keyInfo(data: Uint8Array): { key: boolean; codec: string | null } {
	let key = false;
	let codec: string | null = null;
	for (const nal of nalUnits(data)) {
		const type = nal[0] & 0x1f;
		if (type === 5) key = true;
		if (type === 7 && nal.length >= 4) {
			codec = 'avc1.' + [nal[1], nal[2], nal[3]].map((b) => b.toString(16).padStart(2, '0')).join('');
		}
	}
	return { key, codec };
}

interface Stream {
	decoder: VideoDecoder | null;
	/** The stream has had its key picture (else deltas can't be decoded). */
	started: boolean;
	waiting: Map<number, (p: Planes | null) => void>;
}

/** A decoder for each surface. */
export function createH264(): H264 {
	const streams = new Map<number, Stream>();
	let clock = 0;

	function end(surface: number) {
		const stream = streams.get(surface);
		if (!stream) return;
		streams.delete(surface);
		for (const done of stream.waiting.values()) done(null);
		stream.waiting.clear();
		if (stream.decoder && stream.decoder.state !== 'closed') stream.decoder.close();
	}

	function open(surface: number, codec: string): Stream {
		const stream: Stream = { decoder: null, started: false, waiting: new Map() };
		const decoder = new VideoDecoder({
			output: (frame) => {
				const done = stream.waiting.get(frame.timestamp);
				stream.waiting.delete(frame.timestamp);
				if (!done) {
					frame.close();
					return;
				}
				void planes(frame).then(done, () => done(null));
			},
			error: () => {
				// A broken stream: the next key picture starts a new one.
				if (streams.get(surface) === stream) end(surface);
			}
		});
		decoder.configure({ codec, hardwareAcceleration: 'prefer-software', optimizeForLatency: true });
		stream.decoder = decoder;
		streams.set(surface, stream);
		return stream;
	}

	return {
		decode(surface, raw) {
			const data = annexB(raw);
			const { key, codec } = keyInfo(data);
			let stream = streams.get(surface);
			if (key && (!stream || !stream.started)) {
				if (stream) end(surface);
				stream = open(surface, codec ?? 'avc1.64002a');
			}
			if (!stream?.decoder || (!key && !stream.started)) return Promise.resolve(null);
			stream.started = true;
			const timestamp = ++clock;
			const decoder = stream.decoder;
			const waiting = stream.waiting;
			return new Promise<Planes | null>((resolve) => {
				const timer = setTimeout(() => {
					waiting.delete(timestamp);
					resolve(null);
				}, TIMEOUT_MS);
				waiting.set(timestamp, (p) => {
					clearTimeout(timer);
					resolve(p);
				});
				try {
					decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp, data }));
				} catch {
					waiting.delete(timestamp);
					clearTimeout(timer);
					end(surface);
					resolve(null);
				}
			});
		},
		reset(surface) {
			if (surface < 0) for (const s of [...streams.keys()]) end(s);
			else end(surface);
		}
	};
}

/** A decoded frame's planes as 4:2:0 (I420 as is, NV12 split). */
async function planes(frame: VideoFrame): Promise<Planes | null> {
	try {
		const width = frame.visibleRect?.width ?? frame.displayWidth;
		const height = frame.visibleRect?.height ?? frame.displayHeight;
		const format = frame.format;
		if (format !== 'I420' && format !== 'I420A' && format !== 'NV12') return null;
		const buffer = new Uint8Array(frame.allocationSize());
		const layout = await frame.copyTo(buffer);
		const cw = Math.ceil(width / 2);
		const ch = Math.ceil(height / 2);
		const y = buffer.subarray(layout[0].offset, layout[0].offset + layout[0].stride * height);
		if (format === 'NV12') {
			const uv = buffer.subarray(layout[1].offset);
			const u = new Uint8Array(cw * ch);
			const v = new Uint8Array(cw * ch);
			for (let row = 0; row < ch; row++) {
				const at = row * layout[1].stride;
				for (let col = 0; col < cw; col++) {
					u[row * cw + col] = uv[at + col * 2];
					v[row * cw + col] = uv[at + col * 2 + 1];
				}
			}
			return { width, height, y, u, v, yStride: layout[0].stride, uvStride: cw };
		}
		const u = buffer.subarray(layout[1].offset, layout[1].offset + layout[1].stride * ch);
		const v = buffer.subarray(layout[2].offset, layout[2].offset + layout[2].stride * ch);
		return { width, height, y, u, v, yStride: layout[0].stride, uvStride: layout[1].stride };
	} finally {
		frame.close();
	}
}
