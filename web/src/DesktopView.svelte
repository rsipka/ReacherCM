<!--
	A remote desktop (VNC, RDP) on a canvas: the picture scaled to fit,
	keyboard and mouse sent while it has focus, the clipboard both ways.
-->
<script lang="ts">
	import { onDestroy, onMount } from 'svelte';
	import { t } from '../../src/lib/i18n';
	import type { Remote, Screen } from './lib/remote';

	interface Props {
		/** Logs in and starts the desktop; `signal` ends a login still running when the view goes away. */
		start: (screen: Screen, signal: AbortSignal) => Promise<Remote>;
		/** The tab is showing. */
		active: boolean;
		/** Login failed or the connection ended. */
		onclosed: (error: string | null) => void;
		/** Starting failed (a login error the page may ask about). */
		onfailed: (error: unknown) => void;
	}
	let { start, active, onclosed, onfailed }: Props = $props();

	let canvas: HTMLCanvasElement | undefined = $state();
	let frame: HTMLDivElement | undefined = $state();
	let ctx: CanvasRenderingContext2D | null = null;
	let remote = $state.raw<Remote | null>(null);
	let width = $state(0);
	let height = $state(0);
	let cursor = $state('default');
	let buttons = 0;
	let raf = 0;
	let lastClip = '';
	let ended = false;
	let observer: ResizeObserver | null = null;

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
			lastClip = text;
			// Only works while the page has focus; otherwise the copy waits for
			// the next paste the other way.
			void navigator.clipboard?.writeText(text).catch(() => undefined);
		},
		closed(error) {
			ended = true;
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
		if (active && remote) frame?.focus();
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

	function onKey(e: KeyboardEvent) {
		if (!remote) return;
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
		if (text && text !== lastClip) {
			lastClip = text;
			remote?.clipboard(text);
		}
		flushPaste();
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
	});
</script>

<div class="desktop">
	<div class="bar">
		<button onclick={() => remote?.ctrlAltDel()} disabled={!remote}>{t('web.desktop_ctrl_alt_del')}</button>
		{#if width}<span class="muted">{width} × {height}</span>{/if}
	</div>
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
	.waiting {
		position: absolute;
	}
	.muted {
		color: var(--text-2);
		font-size: 12px;
	}
</style>
