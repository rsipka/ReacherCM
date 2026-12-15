// Remote sound of an RDP session, played with Web Audio. The server sends
// 16-bit PCM blocks (see src-tauri/crates/web-ssh/src/rdp/sound.rs); each is
// queued right after the one before, so playback stays gapless, and a
// little ahead of time to ride out network jitter.

/** What the WebAssembly side sends. */
export type SoundMessage =
	| { type: 'wave'; rate: number; channels: number; data: Uint8Array }
	| { type: 'volume'; left: number; right: number }
	| { type: 'close' };

/** How far ahead of now the next block starts when playback (re)starts. */
const LEAD_S = 0.08;
/** More than this queued means we fell behind: drop to catch up. */
const MAX_QUEUED_S = 1;

export class SoundPlayer {
	private ctx: AudioContext | null = null;
	private gain: GainNode | null = null;
	private next = 0;
	private volume = 1;
	muted = false;

	/** Browsers start audio only after a click or key press on the page. */
	unlock(): void {
		const ctx = this.context();
		if (ctx?.state === 'suspended') void ctx.resume().catch(() => undefined);
	}

	setMuted(muted: boolean): void {
		this.muted = muted;
		this.applyGain();
	}

	handle(message: SoundMessage): void {
		if (message.type === 'volume') {
			this.volume = Math.max(0, Math.min(1, (message.left + message.right) / 2));
			this.applyGain();
		} else if (message.type === 'close') {
			this.next = 0;
		} else {
			this.play(message.rate, message.channels, message.data);
		}
	}

	close(): void {
		void this.ctx?.close().catch(() => undefined);
		this.ctx = null;
		this.gain = null;
	}

	private applyGain() {
		if (this.gain) this.gain.gain.value = this.muted ? 0 : this.volume;
	}

	private context(): AudioContext | null {
		if (this.ctx) return this.ctx;
		if (typeof AudioContext === 'undefined') return null;
		this.ctx = new AudioContext({ latencyHint: 'interactive' });
		this.gain = this.ctx.createGain();
		this.gain.connect(this.ctx.destination);
		this.applyGain();
		return this.ctx;
	}

	private play(rate: number, channels: number, data: Uint8Array) {
		if (this.muted || channels < 1) return;
		const ctx = this.context();
		if (!ctx || !this.gain || ctx.state !== 'running') return;
		const frames = Math.floor(data.byteLength / 2 / channels);
		if (!frames) return;
		const buffer = ctx.createBuffer(channels, frames, rate);
		const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
		for (let c = 0; c < channels; c++) {
			const out = buffer.getChannelData(c);
			for (let i = 0; i < frames; i++) out[i] = view.getInt16((i * channels + c) * 2, true) / 32768;
		}
		const now = ctx.currentTime;
		if (this.next < now || this.next - now > MAX_QUEUED_S) this.next = now + LEAD_S;
		const source = ctx.createBufferSource();
		source.buffer = buffer;
		source.connect(this.gain);
		source.start(this.next);
		this.next += buffer.duration;
	}
}
