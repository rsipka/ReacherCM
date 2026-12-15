<!--
	A remote desktop (VNC, RDP) on a canvas: the picture scaled to fit,
	keyboard and mouse sent while it has focus, the clipboard both ways.
-->
<script lang="ts">
	import { onDestroy, onMount, untrack } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import type { RailWindow, Remote, Screen } from './lib/remote';
	import { SoundPlayer } from './lib/rdp-sound';

	interface Props {
		/** Logs in and starts the desktop; `signal` ends a login still running when the view goes away. */
		start: (screen: Screen, signal: AbortSignal) => Promise<Remote>;
		/** The tab is showing. */
		active: boolean;
		/** Bumped when the tab is chosen on purpose: the remote screen takes
		 *  the keyboard then (not when focus merely moves into the pane). */
		focusRequest?: number;
		/** Login failed or the connection ended. */
		onclosed: (error: string | null) => void;
		/** Starting failed (a login error the page may ask about). */
		onfailed: (error: unknown) => void;
	}
	let { start, active, focusRequest = 0, onclosed, onfailed }: Props = $props();

	let canvas: HTMLCanvasElement | undefined = $state();
	let frame: HTMLDivElement | undefined = $state();
	let ctx: CanvasRenderingContext2D | null = null;
	let remote = $state.raw<Remote | null>(null);
	let width = $state(0);
	let height = $state(0);
	let cursor = $state('default');
	let buttons = 0;
	let raf = 0;
	/** What the remote's clipboard holds as far as we know, text or picture
	 *  (one clipboard, so its kind is part of it): what we sent or it sent
	 *  us. A paste of the same thing isn't sent again. */
	let lastClip = '';
	let ended = false;
	let observer: ResizeObserver | null = null;
	const player = new SoundPlayer();
	/** The remote has played sound (the mute button shows from then on). */
	let hasSound = $state(false);
	let muted = $state(false);
	/** A RemoteApp's windows (the app's window row). */
	let windows = $state<RailWindow[]>([]);
	let notice = $state('');

	/** A picture as `lastClip` keeps it: every byte hashed (two FNV-1a). */
	function pictureKey(png: Uint8Array): string {
		let a = 0x811c9dc5;
		let b = 0x01000193;
		for (let i = 0; i < png.length; i++) {
			a = Math.imul(a ^ png[i], 0x01000193);
			b = Math.imul(b ^ png[i], 0x811c9dc5) ^ (b >>> 15);
		}
		return `picture:${png.length}:${a >>> 0}:${b >>> 0}`;
	}

	function textKey(text: string): string {
		return `text:${text}`;
	}

	const screen: Screen = {
		resize(w, h) {
			width = w;
			height = h;
			if (canvas) {
				canvas.width = w;
				canvas.height = h;
				ctx = canvas.getContext('2d', { alpha: false });
			}
		},
		draw(x, y, w, h, rgba) {
			if (!ctx) return;
			ctx.putImageData(new ImageData(rgba as Uint8ClampedArray<ArrayBuffer>, w, h), x, y);
		},
		cursor(w, h, hx, hy, rgba) {
			if (w < 0) {
				cursor = 'default';
				return;
			}
			if (w === 0 || h === 0) {
				cursor = 'none';
				return;
			}
			const c = document.createElement('canvas');
			c.width = w;
			c.height = h;
			c.getContext('2d')!.putImageData(new ImageData(rgba as Uint8ClampedArray<ArrayBuffer>, w, h), 0, 0);
			cursor = `url(${c.toDataURL()}) ${hx} ${hy}, default`;
		},
		clipboard(text) {
			lastClip = textKey(text);
			// Only works while the page has focus; otherwise the copy waits for
			// the next paste the other way.
			void navigator.clipboard?.writeText(text).catch(() => undefined);
		},
		clipboardPicture(png) {
			lastClip = pictureKey(png);
			// Only works while the page has focus, as with text.
			if (typeof ClipboardItem === 'undefined') return;
			const blob = new Blob([png as Uint8Array<ArrayBuffer>], { type: 'image/png' });
			void navigator.clipboard?.write([new ClipboardItem({ 'image/png': blob })]).catch(() => undefined);
		},
		sound(message) {
			if (message.type === 'wave') hasSound = true;
			player.handle(message);
		},
		windows(list) {
			windows = list;
		},
		notice(message) {
			notice = message;
		},
		closed(error) {
			ended = true;
			player.close();
			cancelAnimationFrame(raf);
			onclosed(error);
		}
	};

	/** Ends a login still in progress when the view goes away. */
	const starting = new AbortController();
	let destroyed = false;

	onMount(async () => {
		let started: Remote;
		try {
			started = await start(screen, starting.signal);
		} catch (e) {
			if (!destroyed) onfailed(e);
			return;
		}
		// The view went away while logging in: nothing is left open.
		if (destroyed) {
			started.close();
			return;
		}
		remote = started;
		if (ended) return;
		const tick = () => {
			if (active && document.visibilityState === 'visible') remote?.refresh();
			raf = requestAnimationFrame(tick);
		};
		raf = requestAnimationFrame(tick);
		if (active) frame?.focus();
		// A desktop that can change size (RDP) follows the view.
		if (remote.fit && frame) {
			observer = new ResizeObserver(() => {
				if (!frame || !remote?.fit || !active) return;
				const w = Math.round(frame.clientWidth) & ~1;
				const h = Math.round(frame.clientHeight);
				if (w > 0 && h > 0 && (w !== width || h !== height)) remote.fit(w, h);
			});
			observer.observe(frame);
		}
	});

	$effect(() => {
		// Not on `active` alone: a pane also turns active when focus moves
		// into it, maybe onto one of its own buttons, which must keep it.
		if (focusRequest && untrack(() => active && remote)) frame?.focus();
	});

	/** Page coordinates to the remote screen's. */
	function point(e: MouseEvent): { x: number; y: number } | null {
		if (!canvas || !width) return null;
		const r = canvas.getBoundingClientRect();
		const x = Math.floor(((e.clientX - r.left) / r.width) * width);
		const y = Math.floor(((e.clientY - r.top) / r.height) * height);
		return { x: Math.max(0, Math.min(width - 1, x)), y: Math.max(0, Math.min(height - 1, y)) };
	}

	function bit(button: number): number {
		// DOM: 0 left, 1 middle, 2 right. RFB and our buttons: bit 0, 1, 2 the same.
		return 1 << Math.min(button, 2);
	}

	function onPointer(e: PointerEvent) {
		const p = point(e);
		if (!p || !remote) return;
		if (e.type === 'pointerdown') {
			player.unlock();
			frame?.focus();
			buttons |= bit(e.button);
			canvas?.setPointerCapture(e.pointerId);
		} else if (e.type === 'pointerup') {
			buttons &= ~bit(e.button);
		}
		remote.pointer(p.x, p.y, buttons);
		e.preventDefault();
	}

	function onWheel(e: WheelEvent) {
		const p = point(e);
		if (!p || !remote || e.deltaY === 0) return;
		e.preventDefault();
		remote.wheel(p.x, p.y, buttons, e.deltaY < 0);
	}

	/** A Ctrl+V (Cmd+V) held back until the browser's paste event has put
	 *  the local clipboard on the remote, so the remote pastes that text. */
	let pendingPaste: { event: KeyboardEvent; timer: ReturnType<typeof setTimeout> } | null = null;

	/** Keys pressed or released while a pasted picture is still being
	 *  converted: sent after it, so Ctrl+V's release can't come first. */
	let heldKeys: KeyboardEvent[] | null = null;

	function onKey(e: KeyboardEvent) {
		if (!remote) return;
		if (e.type === 'keydown') player.unlock();
		if (heldKeys) {
			e.preventDefault();
			heldKeys.push(e);
			return;
		}
		if (e.type === 'keydown' && (e.ctrlKey || e.metaKey) && e.code === 'KeyV' && !e.repeat) {
			// Not prevented, so the browser sends its paste event (asking for
			// the clipboard here would make some browsers show a Paste button).
			flushPaste();
			pendingPaste = { event: e, timer: setTimeout(flushPaste, 150) };
			return;
		}
		e.preventDefault();
		if (e.type === 'keydown') remote.keyDown(e);
		else {
			flushPaste();
			remote.keyUp(e);
		}
	}

	function flushPaste() {
		if (!pendingPaste) return;
		clearTimeout(pendingPaste.timer);
		const { event } = pendingPaste;
		pendingPaste = null;
		remote?.keyDown(event);
	}

	function onPaste(e: ClipboardEvent) {
		e.preventDefault();
		const text = e.clipboardData?.getData('text/plain');
		// Text wins over a picture, as in the app.
		if (text) {
			if (textKey(text) !== lastClip) {
				lastClip = textKey(text);
				remote?.clipboard(text);
			}
			flushPaste();
			return;
		}
		const file = [...(e.clipboardData?.files ?? [])].find((f) => f.type.startsWith('image/'));
		if (!file || !remote?.clipboardPicture) {
			flushPaste();
			return;
		}
		// The picture first, then the held Ctrl+V and any keys since (its
		// release among them), so the remote pastes the picture.
		const timer = pendingPaste?.timer;
		if (timer) clearTimeout(timer);
		heldKeys ??= [];
		void asPng(file)
			.catch(() => null)
			.then((png) => {
				if (png) {
					const key = pictureKey(png);
					if (key !== lastClip) {
						lastClip = key;
						remote?.clipboardPicture?.(png);
					}
				}
				releaseKeys(!!png);
			});
	}

	/** Sends the keys held during a picture paste. With no picture, the
	 *  Ctrl+V is dropped (it would paste what the remote had before). */
	function releaseKeys(paste: boolean) {
		const held = pendingPaste;
		if (paste) flushPaste();
		else if (held) {
			clearTimeout(held.timer);
			pendingPaste = null;
		}
		const keys = heldKeys ?? [];
		heldKeys = null;
		for (const k of keys) {
			// The V's release goes with its press.
			if (!paste && held && k.type === 'keyup' && k.code === held.event.code) continue;
			if (k.type === 'keydown') remote?.keyDown(k);
			else remote?.keyUp(k);
		}
	}

	/** A pasted picture as PNG (other formats drawn and saved as PNG). */
	async function asPng(file: File): Promise<Uint8Array | null> {
		if (file.type === 'image/png') return new Uint8Array(await file.arrayBuffer());
		try {
			const bitmap = await createImageBitmap(file);
			const c = document.createElement('canvas');
			c.width = bitmap.width;
			c.height = bitmap.height;
			c.getContext('2d')!.drawImage(bitmap, 0, 0);
			const blob = await new Promise<Blob | null>((resolve) => c.toBlob(resolve, 'image/png'));
			return blob ? new Uint8Array(await blob.arrayBuffer()) : null;
		} catch {
			return null;
		}
	}

	function toggleMute() {
		muted = !muted;
		player.setMuted(muted);
		frame?.focus();
	}

	function windowClick(w: RailWindow) {
		remote?.windowCommand?.(w.id, w.state === 'minimized' ? 'restore' : 'activate');
		frame?.focus();
	}

	function onBlur() {
		remote?.releaseAll();
		if (buttons && remote) {
			buttons = 0;
		}
	}

	onDestroy(() => {
		destroyed = true;
		starting.abort();
		observer?.disconnect();
		cancelAnimationFrame(raf);
		remote?.close();
		remote = null;
		player.close();
	});
</script>

<div class="desktop">
	<div class="bar">
		<button onclick={() => remote?.ctrlAltDel()} disabled={!remote}>{t('web.desktop_ctrl_alt_del')}</button>
		{#if hasSound}
			<button onclick={toggleMute} aria-pressed={muted} title={muted ? t('titlebar.unmute') : t('titlebar.mute')}>
				{muted ? '🔇' : '🔊'}
			</button>
		{/if}
		{#if width}<span class="muted">{width} × {height}</span>{/if}
	</div>
	{#if notice}<p class="notice" role="alert">{notice}</p>{/if}
	{#if windows.length}
		<div class="rail-row" role="toolbar" aria-label={t('rdp.remote_app_windows')}>
			{#each windows as w (w.id)}
				<div class="rail-win" class:minimized={w.state === 'minimized'}>
					<button type="button" class="rail-title" title={w.title} onclick={() => windowClick(w)}>{w.title || t('rdp.remote_app_untitled')}</button>
					<button
						type="button"
						class="rail-close"
						title={t('rdp.remote_app_close')}
						aria-label={t('rdp.remote_app_close')}
						onclick={() => remote?.windowCommand?.(w.id, 'close')}>×</button
					>
				</div>
			{/each}
		</div>
	{/if}
	<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
	<div
		class="frame"
		tabindex="0"
		role="application"
		aria-label={t('web.desktop_label')}
		bind:this={frame}
		onkeydown={onKey}
		onkeyup={onKey}
		onblur={onBlur}
		onpaste={onPaste}
	>
		<canvas
			bind:this={canvas}
			style:cursor
			onpointerdown={onPointer}
			onpointermove={onPointer}
			onpointerup={onPointer}
			onwheel={onWheel}
			oncontextmenu={(e) => e.preventDefault()}
		></canvas>
		{#if !width}<p class="muted waiting">{t('web.ssh_connecting')}</p>{/if}
	</div>
</div>

<style>
	.desktop {
		display: flex;
		flex-direction: column;
		gap: 8px;
		height: 100%;
		min-height: 0;
	}
	.bar {
		display: flex;
		align-items: center;
		gap: 10px;
	}
	.bar button {
		padding: 3px 10px;
		font-size: 12px;
	}
	.frame {
		flex: 1;
		min-height: 0;
		background: #000;
		border-radius: 8px;
		display: flex;
		align-items: center;
		justify-content: center;
		overflow: hidden;
		position: relative;
	}
	.frame:focus {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
	}
	canvas {
		max-width: 100%;
		max-height: 100%;
		touch-action: none;
		image-rendering: auto;
	}
	.notice {
		margin: 0;
		padding: 6px 10px;
		border-radius: 6px;
		background: var(--bg-2, rgba(255, 170, 0, 0.12));
		color: var(--text);
		font-size: 12px;
	}
	.rail-row {
		display: flex;
		gap: 4px;
		overflow-x: auto;
		flex: none;
	}
	.rail-win {
		flex: none;
		display: flex;
		align-items: center;
		max-width: 240px;
		border: 1px solid var(--border);
		border-radius: 6px;
	}
	.rail-win.minimized {
		opacity: 0.6;
	}
	.rail-title,
	.rail-close {
		font-size: 12px;
		background: transparent;
		border: none;
		color: var(--text);
		padding: 3px 8px;
	}
	.rail-title {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.rail-close {
		padding: 3px 6px;
		color: var(--text-2);
	}
	.waiting {
		position: absolute;
	}
	.muted {
		color: var(--text-2);
		font-size: 12px;
	}
</style>
