//! VNC in the web app, with the same client as the app (vnc-rs), the app's
//! own Mac login (`src-tauri/src/vnc/apple.rs`) and its VeNCrypt steps
//! (`src-tauri/src/vnc/vencrypt.rs`). The picture is kept here and each
//! change goes to the page as an RGBA rectangle to draw.
//!
//! With encryption (VeNCrypt, or TLS from the first byte as an iDRAC with
//! SSL encryption wants) it takes two steps, as RDP does: `WebVnc.begin`
//! runs TLS and hands back the server's certificate for the page to judge,
//! then `VncStart.finish` logs in.

#[path = "../../../src/vnc/apple.rs"]
#[allow(dead_code)]
mod apple;
#[path = "../../../src/vnc/vencrypt.rs"]
mod vencrypt;

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Function, Promise, Uint8ClampedArray};
use tokio::sync::mpsc;
use vnc::{PixelFormat, VncConnector, VncEncoding, VncEvent, X11Event};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use crate::cert::{hex_fingerprint, tls, Tls};
use crate::js_err;
use crate::tcp::{BoxIo, Keep, WebTcp};

/// vnc-rs wants a stream it could move between threads. The page has one
/// thread, so nothing ever does.
struct OneThreadIo(BoxIo);
// SAFETY: WebAssembly in the page runs on a single thread; the stream is
// never sent to or shared with another one.
unsafe impl Sync for OneThreadIo {}

impl tokio::io::AsyncRead for OneThreadIo {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for OneThreadIo {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }
    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
    }
}

enum Input {
    Event(X11Event),
    Close,
}

/// The page's callbacks.
struct Page {
    on_resize: Function,
    on_draw: Function,
    on_cursor: Function,
    on_clipboard: Function,
}

/// The remote screen, in RGBA.
#[derive(Default)]
struct Screen {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Screen {
    fn resize(&mut self, width: u16, height: u16) {
        self.width = usize::from(width);
        self.height = usize::from(height);
        self.pixels = vec![0; self.width * self.height * 4];
    }

    fn fits(&self, x: u16, y: u16, w: u16, h: u16) -> bool {
        usize::from(x) + usize::from(w) <= self.width && usize::from(y) + usize::from(h) <= self.height
    }

    /// RGBX rows into the picture; X becomes opaque.
    fn blit(&mut self, x: u16, y: u16, w: u16, h: u16, data: &[u8]) {
        let (x, y, w, h) = (usize::from(x), usize::from(y), usize::from(w), usize::from(h));
        if data.len() < w * h * 4 {
            return;
        }
        for row in 0..h {
            let at = ((y + row) * self.width + x) * 4;
            let line = &mut self.pixels[at..at + w * 4];
            line.copy_from_slice(&data[row * w * 4..(row + 1) * w * 4]);
            for px in line.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
    }

    fn copy(&mut self, dst: (u16, u16), src: (u16, u16), w: u16, h: u16) {
        let (w, h) = (usize::from(w) * 4, usize::from(h));
        let (dx, dy, sx, sy) = (usize::from(dst.0), usize::from(dst.1), usize::from(src.0), usize::from(src.1));
        let rows: Vec<usize> = if dy > sy { (0..h).rev().collect() } else { (0..h).collect() };
        for row in rows {
            let from = ((sy + row) * self.width + sx) * 4;
            let to = ((dy + row) * self.width + dx) * 4;
            self.pixels.copy_within(from..from + w, to);
        }
    }

    /// A rectangle of the picture, as the page draws it.
    fn rect(&self, x: u16, y: u16, w: u16, h: u16) -> Uint8ClampedArray {
        let (x, y, w, h) = (usize::from(x), usize::from(y), usize::from(w), usize::from(h));
        let mut out = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            let at = ((y + row) * self.width + x) * 4;
            out.extend_from_slice(&self.pixels[at..at + w * 4]);
        }
        Uint8ClampedArray::from(&out[..])
    }
}

impl Page {
    fn draw(&self, screen: &Screen, x: u16, y: u16, w: u16, h: u16) {
        if w == 0 || h == 0 {
            return;
        }
        let args = js_sys::Array::of5(
            &x.into(),
            &y.into(),
            &w.into(),
            &h.into(),
            &screen.rect(x, y, w, h),
        );
        let _ = self.on_draw.apply(&JsValue::NULL, &args);
    }

    fn resized(&self, screen: &Screen) {
        let _ = self.on_resize.call2(&JsValue::NULL, &(screen.width as u32).into(), &(screen.height as u32).into());
    }
}

/// A VNC desktop.
#[wasm_bindgen]
pub struct WebVnc {
    input: mpsc::UnboundedSender<Input>,
    _keep: Keep,
}

#[wasm_bindgen]
impl WebVnc {
    /// Log in over `tcp` (which is used up) and start showing the desktop.
    /// `username` is for a Mac (empty: a plain VNC password, or none);
    /// `privatePath` allows a Mac's older login, only when nobody can be in
    /// the middle (through SSH). `onResize(width, height)` comes first, then
    /// `onDraw(x, y, w, h, rgba)` for each change; `onCursor(w, h, hotX,
    /// hotY, rgba)` (w 0: hidden), `onClipboard(text)`, and `onClose(error or
    /// null)` once the connection ends. `stop` ends the login (see
    /// `stop.rs`), dropping the connection.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        tcp: WebTcp,
        username: String,
        password: String,
        private_path: bool,
        on_resize: Function,
        on_draw: Function,
        on_cursor: Function,
        on_clipboard: Function,
        on_close: Function,
        stop: Option<Promise>,
    ) -> Promise {
        let mut tcp = tcp;
        let io = tcp.io.take();
        let keep = tcp.keep.take();
        future_to_promise(async move {
            let mut io = io.ok_or_else(|| js_err("the connection is closed"))?;
            let started = async move {
                let login = apple::Login { username: &username, password: &password, private_path };
                let prelude = apple::negotiate(&mut io, &login).await.map_err(js_err)?;
                let stream = OneThreadIo(Box::new(apple::Shim::new(io, prelude)));
                let page = Page { on_resize, on_draw, on_cursor, on_clipboard };
                run(stream, password, page, on_close, keep).await
            };
            Ok(crate::stop::guarded(started, stop).await?.into())
        })
    }

    /// With encryption, the first step over `tcp` (used up): `encryption`
    /// is the session's `vencrypt` (TLS negotiated inside RFB) or `tls` (the
    /// whole connection, as an iDRAC with SSL encryption on). Resolves to a
    /// `VncStart` whose `certificate()` the page checks before `finish`.
    /// `hasUsername`: a user name will be given (VeNCrypt's X509Plain);
    /// a server that wants one fails with `vnc_needs_username` without it.
    /// `stop` ends the attempt (see `stop.rs`), dropping the connection.
    pub fn begin(tcp: WebTcp, encryption: String, host: String, has_username: bool, stop: Option<Promise>) -> Promise {
        let mut tcp = tcp;
        let io = tcp.io.take();
        let keep = tcp.keep.take();
        future_to_promise(async move {
            let mut io = io.ok_or_else(|| js_err("the connection is closed"))?;
            let begun = async move {
                let subtype = match encryption.as_str() {
                    "vencrypt" => Some(vencrypt::before_tls(&mut io, has_username).await.map_err(|e| {
                        js_err(if e == vencrypt::NEEDS_USERNAME { "vnc_needs_username" } else { e.as_str() })
                    })?),
                    "tls" => None,
                    other => return Err(js_err(format!("unknown VNC encryption: {other}"))),
                };
                let (tls, certificate) = tls(io, &host, "vnc-server")
                    .await
                    .map_err(|e| js_err(format!("TLS with the VNC server failed: {e}")))?;
                Ok(Begun { tls, subtype, certificate, keep })
            };
            let begun = crate::stop::guarded(begun, stop).await?;
            Ok(VncStart { inner: RefCell::new(Some(begun)) }.into())
        })
    }
}

/// A VNC connection with TLS running, its certificate not yet accepted.
struct Begun {
    tls: Tls,
    /// VeNCrypt's subtype; None for TLS from the first byte.
    subtype: Option<u32>,
    certificate: Vec<u8>,
    keep: Keep,
}

/// The first step of an encrypted VNC connection: see `WebVnc.begin`.
#[wasm_bindgen]
pub struct VncStart {
    inner: RefCell<Option<Begun>>,
}

#[wasm_bindgen]
impl VncStart {
    /// The server's certificate: `{ algorithm, fingerprint }`, the
    /// fingerprint as the app saves a VNC session's trusted ones (SHA-256,
    /// `AB:CD:..`).
    pub fn certificate(&self) -> JsValue {
        let inner = self.inner.borrow();
        let Some(begun) = inner.as_ref() else { return JsValue::NULL };
        let out = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&out, &"algorithm".into(), &"x509 certificate".into());
        let _ = js_sys::Reflect::set(&out, &"fingerprint".into(), &hex_fingerprint(&begun.certificate).into());
        out.into()
    }

    /// The certificate accepted: log in inside TLS and show the desktop.
    /// The rest as `WebVnc.start`.
    #[allow(clippy::too_many_arguments)]
    pub fn finish(
        &self,
        username: String,
        password: String,
        private_path: bool,
        on_resize: Function,
        on_draw: Function,
        on_cursor: Function,
        on_clipboard: Function,
        on_close: Function,
        stop: Option<Promise>,
    ) -> Promise {
        let begun = self.inner.borrow_mut().take();
        future_to_promise(async move {
            let Begun { mut tls, subtype, keep, .. } = begun.ok_or_else(|| js_err("the connection is closed"))?;
            let started = async move {
                let prelude = match subtype {
                    Some(subtype) => vencrypt::after_tls(&mut tls, subtype, &username, &password).await.map_err(vencrypt_error)?,
                    None => {
                        let login = apple::Login { username: &username, password: &password, private_path };
                        apple::negotiate(&mut tls, &login).await.map_err(js_err)?
                    }
                };
                let stream = OneThreadIo(Box::new(apple::Shim::new(tls, prelude)));
                let page = Page { on_resize, on_draw, on_cursor, on_clipboard };
                run(stream, password, page, on_close, keep).await
            };
            Ok(crate::stop::guarded(started, stop).await?.into())
        })
    }
}

/// VeNCrypt's refused login as the page asks again for it.
fn vencrypt_error(message: String) -> JsValue {
    if message.starts_with("Wrong VNC user name or password") {
        js_err("vnc_wrong_password")
    } else {
        js_err(message)
    }
}

/// vnc-rs over `stream` (logged in, or to log in with `password`), drawing
/// on the page until the connection ends.
async fn run(stream: OneThreadIo, password: String, page: Page, on_close: Function, keep: Keep) -> Result<WebVnc, JsValue> {
    let client = VncConnector::new(stream)
        .set_auth_method(std::future::ready(Ok(password.clone())))
        .add_encoding(VncEncoding::Tight)
        .add_encoding(VncEncoding::Zrle)
        .add_encoding(VncEncoding::Trle)
        .add_encoding(VncEncoding::CopyRect)
        .add_encoding(VncEncoding::Raw)
        .add_encoding(VncEncoding::CursorPseudo)
        .add_encoding(VncEncoding::DesktopSizePseudo)
        .add_encoding(VncEncoding::ExtendedDesktopSizePseudo)
        .add_encoding(VncEncoding::LastRectPseudo)
        .allow_shared(true)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .map_err(login_error)?
        .try_start()
        .await
        .map_err(login_error)?
        .finish()
        .map_err(login_error)?;

    let (input, mut commands) = mpsc::unbounded_channel::<Input>();
    let client = Rc::new(client);
    spawn_local(async move {
        let mut screen = Screen::default();
        let mut closed_here = false;
        let error: Option<String> = loop {
            tokio::select! {
                biased;
                cmd = commands.recv() => match cmd {
                    None | Some(Input::Close) => {
                        closed_here = true;
                        break None;
                    }
                    Some(Input::Event(event)) => {
                        if let Err(e) = client.input(event).await {
                            break Some(e.to_string());
                        }
                    }
                },
                event = client.recv_event() => match event {
                    Ok(event) => {
                        if let Some(e) = absorb(event, &mut screen, &page) {
                            break Some(e);
                        }
                    }
                    Err(e) => break Some(e.to_string()),
                },
            }
        };
        let _ = client.close().await;
        let reason = error.filter(|_| !closed_here).map(JsValue::from).unwrap_or(JsValue::NULL);
        let _ = on_close.call1(&JsValue::NULL, &reason);
    });
    Ok(WebVnc { input, _keep: keep })
}

#[wasm_bindgen]
impl WebVnc {
    /// Ask for what changed since the last picture. The page calls this on
    /// every animation frame it is visible.
    pub fn refresh(&self) {
        let _ = self.input.send(Input::Event(X11Event::Refresh));
    }

    /// The whole picture again.
    #[wasm_bindgen(js_name = fullRefresh)]
    pub fn full_refresh(&self) {
        let _ = self.input.send(Input::Event(X11Event::FullRefresh));
    }

    /// An X11 keysym going down or up.
    pub fn key(&self, keysym: u32, down: bool) {
        let _ = self.input.send(Input::Event(X11Event::KeyEvent((keysym, down).into())));
    }

    /// The pointer at `x, y` with these buttons held (bit 0 left, 1 middle,
    /// 2 right, 3/4 wheel up/down).
    pub fn pointer(&self, x: u16, y: u16, buttons: u8) {
        let _ = self.input.send(Input::Event(X11Event::PointerEvent((x, y, buttons).into())));
    }

    /// Text for the remote clipboard. RFB carries Latin-1; anything past
    /// ASCII would arrive garbled, so it goes as `?`.
    pub fn clipboard(&self, text: String) {
        let text: String = text.chars().filter(|c| *c != '\r').map(|c| if c.is_ascii() { c } else { '?' }).collect();
        if !text.is_empty() {
            let _ = self.input.send(Input::Event(X11Event::CopyText(text)));
        }
    }

    /// End the connection.
    pub fn close(&self) {
        let _ = self.input.send(Input::Close);
    }
}

/// Apply one event; returns an error that ends the session.
fn absorb(event: VncEvent, screen: &mut Screen, page: &Page) -> Option<String> {
    match event {
        VncEvent::SetResolution(s) => {
            screen.resize(s.width, s.height);
            page.resized(screen);
        }
        VncEvent::DesktopUpdate(update) => {
            if let Some(layout) = update.layout {
                if usize::from(layout.width) != screen.width || usize::from(layout.height) != screen.height {
                    screen.resize(layout.width, layout.height);
                    page.resized(screen);
                }
            }
        }
        VncEvent::RawImage(r, data) if screen.fits(r.x, r.y, r.width, r.height) => {
            screen.blit(r.x, r.y, r.width, r.height, &data);
            page.draw(screen, r.x, r.y, r.width, r.height);
        }
        VncEvent::Copy(dst, src)
            if screen.fits(dst.x, dst.y, dst.width, dst.height) && screen.fits(src.x, src.y, dst.width, dst.height) =>
        {
            screen.copy((dst.x, dst.y), (src.x, src.y), dst.width, dst.height);
            page.draw(screen, dst.x, dst.y, dst.width, dst.height);
        }
        VncEvent::JpegImage(r, data) if screen.fits(r.x, r.y, r.width, r.height) => {
            if let Ok(pixels) = decode_jpeg(&data, r.width, r.height) {
                screen.blit(r.x, r.y, r.width, r.height, &pixels);
                page.draw(screen, r.x, r.y, r.width, r.height);
            }
        }
        VncEvent::SetCursor(r, data) => {
            // The rectangle's corner is the hotspot; the mask is in the alpha.
            let (w, h) = if data.len() >= usize::from(r.width) * usize::from(r.height) * 4 { (r.width, r.height) } else { (0, 0) };
            let pixels = Uint8ClampedArray::from(&data[..usize::from(w) * usize::from(h) * 4]);
            let args = js_sys::Array::of5(&w.into(), &h.into(), &r.x.into(), &r.y.into(), &pixels);
            let _ = page.on_cursor.apply(&JsValue::NULL, &args);
        }
        VncEvent::Text(text) => {
            let _ = page.on_clipboard.call1(&JsValue::NULL, &text.into());
        }
        VncEvent::Error(e) => return Some(e),
        _ => {}
    }
    None
}

fn login_error(e: vnc::VncError) -> JsValue {
    js_err(match e {
        vnc::VncError::WrongPassword => "vnc_wrong_password".to_string(),
        // The server's own reason for a refused VNC password.
        vnc::VncError::General(m) if m.to_lowercase().contains("authentication fail") => "vnc_wrong_password".to_string(),
        vnc::VncError::NoPassword => "vnc_needs_password".to_string(),
        vnc::VncError::General(m) if m.contains("not been implemented") => "vnc_unsupported_login".to_string(),
        other => other.to_string(),
    })
}

/// A Tight JPEG rectangle, as RGBA of exactly `width × height`.
fn decode_jpeg(data: &[u8], width: u16, height: u16) -> Result<Vec<u8>, String> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    use zune_jpeg::JpegDecoder;

    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions().ok_or("no dimensions")?;
    if (w, h) != (usize::from(width), usize::from(height)) {
        return Err(format!("{w}x{h} image for a {width}x{height} rectangle"));
    }
    Ok(pixels)
}
