//! RDP in the web app, with IronRDP like the app. The browser cannot reach
//! the server itself, so the connection is the same Link (or SSH) byte
//! stream as a terminal's, and TLS and the login (CredSSP/NLA) run here.
//!
//! Two steps, so the page can ask about the server's certificate before any
//! password is sent: `WebRdp.begin` negotiates and runs TLS, and the
//! `RdpStart` it gives back logs in with `finish`.
//!
//! As in the app: the graphics pipeline when asked for (its H.264 decoded
//! by the browser, see `gfx`), remote sound (`sound`), text and pictures on
//! the clipboard both ways, and a RemoteApp's windows inside the tab
//! (`rail`).

mod gfx;
mod rail;
mod sound;

use std::cell::RefCell;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse,
    FormatDataRequest, FormatDataResponse, LockDataId, OwnedFormatDataResponse,
};
use ironrdp_cliprdr::pdu::ClipboardFormatName;
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::ConnectionActivationState;
use ironrdp_connector::{ClientConnector, Credentials, DesktopSize, ServerName};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::geometry::{InclusiveRectangle, Rectangle as _};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{composite_graphics_pipeline, ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{LocalTokioFramed, NetworkClient};
use js_sys::{Function, Promise, Uint8ClampedArray};
use sha2::Digest as _;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use crate::cert::{tls, Tls};
use crate::js_err;
use crate::tcp::{Keep, WebTcp};

/// Biggest desktop asked for; bigger is clamped (as in the app).
const MAX_SIDE: u16 = 8192;

/// Logged in and running: a desktop.
#[wasm_bindgen]
pub struct WebRdp {
    input: mpsc::UnboundedSender<Input>,
    /// Keys and buttons held, so a lost focus can let everything go.
    state: RefCell<Database>,
    _keep: Keep,
}

/// Negotiated and encrypted, not logged in yet.
#[wasm_bindgen]
pub struct RdpStart {
    inner: RefCell<Option<Started>>,
}

struct Started {
    tls: Tls,
    connector: ClientConnector,
    upgrade: ironrdp_tokio::ShouldUpgrade,
    server_name: String,
    certificate: Vec<u8>,
    clipboard: mpsc::UnboundedReceiver<Clip>,
    asked: Asked,
    sound: mpsc::UnboundedReceiver<sound::Sound>,
    gfx: Option<gfx::Gfx>,
    remote_app: Option<ironrdp_rail::pdu::ExecutePdu>,
    keep: Keep,
}

enum Input {
    Fast(Vec<FastPathInputEvent>),
    Clipboard(String),
    /// A picture (PNG) for the remote clipboard.
    Picture(Vec<u8>),
    /// A RemoteApp window's command.
    Window(u32, String),
    Resize(u32, u32),
    Close,
}

/// From the clipboard channel to the session loop.
#[derive(Debug)]
enum Clip {
    /// The server has text: ask for it.
    RemoteHasText,
    /// The server has a picture (and no text) in this format: ask for it.
    RemoteHasPicture(ClipboardFormatId, Picture),
    /// The server asks for ours, in this format.
    Wants(ClipboardFormatId),
    /// The server's text.
    Text(String),
    /// The server's picture, as PNG.
    Png(Vec<u8>),
    /// The channel is up: offer what we have.
    Ready,
}

/// The forms a picture comes in on the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picture {
    Png,
    DibV5,
    Dib,
}

/// What was last asked of the server, so its answer is read as that.
type Asked = Arc<Mutex<Option<Picture>>>;

/// The id this side gives the PNG format it offers (as the app).
const PNG_FORMAT_ID: u32 = 0xC0A1;
/// The names the PNG format goes by: Windows apps register "PNG", others
/// the MIME type.
const PNG_NAMES: [&str; 2] = ["PNG", "image/png"];

/// What we last put on the remote clipboard.
#[derive(Default)]
enum Ours {
    #[default]
    Nothing,
    Text(String),
    Picture { png: Vec<u8>, dib: Option<Vec<u8>>, dibv5: Option<Vec<u8>> },
}

impl Ours {
    /// A local picture in the forms it is offered in: PNG always, the DIBs
    /// when it converts.
    fn picture(png: Vec<u8>) -> Self {
        let dib = ironrdp_cliprdr_format::bitmap::png_to_cf_dib(&png).ok();
        let dibv5 = ironrdp_cliprdr_format::bitmap::png_to_cf_dibv5(&png).ok();
        Self::Picture { png, dib, dibv5 }
    }

    fn formats(&self) -> Vec<ClipboardFormat> {
        match self {
            Self::Nothing => Vec::new(),
            Self::Text(_) => vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)],
            Self::Picture { dib, dibv5, .. } => {
                let mut formats = Vec::new();
                if dibv5.is_some() {
                    formats.push(ClipboardFormat::new(ClipboardFormatId::CF_DIBV5));
                }
                if dib.is_some() {
                    formats.push(ClipboardFormat::new(ClipboardFormatId::CF_DIB));
                }
                formats.push(ClipboardFormat::new(ClipboardFormatId::new(PNG_FORMAT_ID)).with_name(ClipboardFormatName::new_static("PNG")));
                formats
            }
        }
    }

    /// Our data in the format asked for, or nothing (an error reply).
    fn data(&self, format: ClipboardFormatId) -> Option<OwnedFormatDataResponse> {
        match self {
            Self::Text(text) if format == ClipboardFormatId::CF_UNICODETEXT => Some(OwnedFormatDataResponse::new_unicode_string(text)),
            Self::Picture { png, dib, dibv5 } => {
                let bytes = if format == ClipboardFormatId::new(PNG_FORMAT_ID) {
                    Some(png)
                } else if format == ClipboardFormatId::CF_DIBV5 {
                    dibv5.as_ref()
                } else if format == ClipboardFormatId::CF_DIB {
                    dib.as_ref()
                } else {
                    None
                };
                bytes.map(|b| OwnedFormatDataResponse::new_data(b.clone()))
            }
            _ => None,
        }
    }
}

/// The picture to ask the remote for, if it copied one: PNG keeps alpha,
/// a DIBV5 may, a plain DIB does not.
fn pick_picture(formats: &[ClipboardFormat]) -> Option<(ClipboardFormatId, Picture)> {
    let named_png = formats.iter().find(|f| f.name().is_some_and(|n| PNG_NAMES.iter().any(|p| n.value().eq_ignore_ascii_case(p))));
    if let Some(f) = named_png {
        return Some((f.id(), Picture::Png));
    }
    let has = |id| formats.iter().any(|f| f.id() == id);
    if has(ClipboardFormatId::CF_DIBV5) {
        return Some((ClipboardFormatId::CF_DIBV5, Picture::DibV5));
    }
    has(ClipboardFormatId::CF_DIB).then_some((ClipboardFormatId::CF_DIB, Picture::Dib))
}

/// A remote picture as PNG.
fn to_png(kind: Picture, data: &[u8]) -> Option<Vec<u8>> {
    match kind {
        Picture::Png => Some(data.to_vec()),
        Picture::DibV5 => ironrdp_cliprdr_format::bitmap::dibv5_to_png(data).ok(),
        Picture::Dib => ironrdp_cliprdr_format::bitmap::dib_to_png(data).ok(),
    }
}

#[wasm_bindgen]
impl WebRdp {
    /// Negotiate over `tcp` (used up) and run TLS. `serverName` is the host
    /// as the session names it (CredSSP checks it); the login is sent only
    /// by `RdpStart.finish`, once the page has accepted the certificate.
    /// `options` is the session's saved `rdp` settings as JSON (or empty);
    /// `stop` ends the attempt (see `stop.rs`). `display` is
    /// `{ gfx, thinClient, h264 }`: the graphics pipeline (the app's
    /// setting), announced as a thin client (older picture formats only),
    /// and the page's H.264 decoder (`web/src/lib/h264.ts`) or null.
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        tcp: WebTcp,
        server_name: String,
        username: String,
        password: String,
        domain: String,
        width: u16,
        height: u16,
        options: String,
        stop: Option<Promise>,
        display: JsValue,
    ) -> Promise {
        let mut tcp = tcp;
        let io = tcp.io.take();
        let keep = tcp.keep.take();
        future_to_promise(async move {
            let io = io.ok_or_else(|| js_err("the connection is closed"))?;
            let options: Options = if options.trim().is_empty() {
                Options::default()
            } else {
                serde_json::from_str(&options).map_err(|e| js_err(format!("rdp settings: {e}")))?
            };
            let mut config = options.apply(config(username, password, domain, width, height));
            let flag = |name: &str| js_sys::Reflect::get(&display, &name.into()).ok().and_then(|v| v.as_bool()).unwrap_or(false);
            let remote_app = options.remote_app();
            // A RemoteApp's windows come as surfaces of their own over the
            // graphics pipeline; the app keeps it off for one, and so here.
            let gfx = (flag("gfx") && remote_app.is_none()).then(|| {
                let decoder = js_sys::Reflect::get(&display, &"h264".into())
                    .ok()
                    .and_then(|v| gfx::PageDecoder::from_js(&v))
                    .map(|d| Box::new(d) as Box<dyn gfx::Decoder>);
                gfx::Gfx::new(decoder, flag("thinClient"))
            });
            config.support_dyn_vc_gfx_protocol = gfx.is_some();
            config.remote_application_mode = remote_app.is_some();
            let plays_sound = options.sound.as_deref() != Some("off");
            config.enable_audio_playback = plays_sound;
            let client_name = config.client_name.clone();
            let (desktop_w, desktop_h) = (config.desktop_size.width, config.desktop_size.height);
            // The browser has no local address to tell; the server only logs it.
            let client_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 33899));
            let mut connector = ClientConnector::new(config, client_addr);
            if let Some(cluster) = options.cluster_data() {
                connector = connector.with_cluster_data(cluster);
            }
            let (clip_tx, clipboard) = mpsc::unbounded_channel();
            let asked = Asked::default();
            connector.attach_static_channel(CliprdrClient::new(Box::new(ClipBackend { tx: clip_tx, asked: asked.clone() })));
            let (sound_tx, sound) = mpsc::unbounded_channel();
            if plays_sound {
                connector.attach_static_channel(sound::channel(sound_tx, options.audio_quality.as_deref()));
                // Windows sends sound only to a client that also announces
                // device redirection (MS-RDPEA Appendix A<1>): one with no devices.
                connector.attach_static_channel(ironrdp_rdpdr::Rdpdr::new(Box::new(ironrdp_rdpdr::NoopRdpdrBackend), client_name));
            }
            if remote_app.is_some() {
                connector.attach_static_channel(rail::RailClient::new(0, desktop_w, desktop_h));
            }
            let mut drdynvc = DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
            let gfx = match gfx {
                Some((gfx, gate)) => {
                    drdynvc = drdynvc.with_dynamic_channel(gate);
                    Some(gfx)
                }
                None => None,
            };
            connector.attach_static_channel(drdynvc);

            let negotiated = async {
                let mut framed = LocalTokioFramed::new(io);
                let upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector).await.map_err(connect_error)?;
                let (io, leftover) = framed.into_inner();
                if !leftover.is_empty() {
                    return Err(js_err("unexpected data before TLS"));
                }
                let (tls, certificate) = tls(io, &server_name, "rdp-server").await.map_err(js_err)?;
                Ok((upgrade, tls, certificate))
            };
            let (upgrade, tls, certificate) = crate::stop::guarded(negotiated, stop).await?;
            let started = Started {
                tls,
                connector,
                upgrade,
                server_name,
                certificate,
                clipboard,
                asked,
                sound,
                gfx,
                remote_app,
                keep,
            };
            Ok(RdpStart { inner: RefCell::new(Some(started)) }.into())
        })
    }

    /// Fast-path input, from `ironrdp-input` operations.
    fn send(&self, events: impl IntoIterator<Item = FastPathInputEvent>) {
        let events: Vec<_> = events.into_iter().collect();
        if !events.is_empty() {
            let _ = self.input.send(Input::Fast(events));
        }
    }
}

#[wasm_bindgen]
impl RdpStart {
    /// The server's certificate: `{ fingerprint }` as the app saves it
    /// (`SHA256:` and unpadded base64 of the DER).
    pub fn certificate(&self) -> JsValue {
        let inner = self.inner.borrow();
        let Some(started) = inner.as_ref() else { return JsValue::NULL };
        let fingerprint = format!(
            "SHA256:{}",
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(sha2::Sha256::digest(&started.certificate))
        );
        let out = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&out, &"algorithm".into(), &"x509 certificate".into());
        let _ = js_sys::Reflect::set(&out, &"fingerprint".into(), &fingerprint.into());
        out.into()
    }

    /// Log in and start showing the desktop. `onResize(width, height)` comes
    /// first, then `onDraw(x, y, w, h, rgba)` for each change, `onCursor(w,
    /// h, hotX, hotY, rgba)` (w 0: hidden, w -1: the default arrow),
    /// `onClipboard(text, or a PNG as Uint8Array)`, `onEvent(kind, value)`
    /// (`sound` with `{ type: wave | volume | close, ... }`, `windows` with
    /// the RemoteApp window row as JSON, `remote_app_error` with why its
    /// launch failed) and `onClose(error or null)`.
    pub fn finish(
        &self,
        on_resize: Function,
        on_draw: Function,
        on_cursor: Function,
        on_clipboard: Function,
        on_event: Function,
        on_close: Function,
        stop: Option<Promise>,
    ) -> Promise {
        let started = self.inner.borrow_mut().take();
        future_to_promise(async move {
            let Started { tls, mut connector, upgrade, server_name, certificate, clipboard, asked, sound, gfx, remote_app, keep } =
                started.ok_or_else(|| js_err("already started"))?;
            let public_key = server_public_key(&certificate).map_err(js_err)?;
            // The login: `stop` ends it (see `stop.rs`), dropping the connection.
            let login = async move {
                let mut framed = LocalTokioFramed::new(tls);
                let upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
                let result = ironrdp_tokio::connect_finalize(
                    upgraded,
                    connector,
                    &mut framed,
                    &mut NoNetwork,
                    ServerName::new(server_name),
                    public_key,
                    None,
                )
                .await
                .map_err(connect_error)?
                .into_connected()
                .map_err(|e| js_err(format!("{e:?}")))?;
                Ok((framed, result))
            };
            let (framed, result) = crate::stop::guarded(login, stop).await?;

            let (input, commands) = mpsc::unbounded_channel::<Input>();
            let page = Page { on_resize, on_draw, on_cursor, on_clipboard, on_event };
            let channels = Channels { commands, clipboard, asked, sound, gfx, remote_app };
            spawn_local(async move {
                let reason = run(framed, result, channels, &page).await;
                let reason = reason.map(JsValue::from).unwrap_or(JsValue::NULL);
                let _ = on_close.call1(&JsValue::NULL, &reason);
            });
            Ok(WebRdp { input, state: RefCell::new(Database::new()), _keep: keep }.into())
        })
    }
}

#[wasm_bindgen]
impl WebRdp {
    fn apply(&self, ops: impl IntoIterator<Item = Operation>) {
        let events = self.state.borrow_mut().apply(ops);
        self.send(events);
    }

    /// A key by its PC scancode (`extended`: E0-prefixed).
    pub fn key(&self, code: u8, extended: bool, down: bool) {
        let code = Scancode::from_u8(extended, code);
        self.apply([if down { Operation::KeyPressed(code) } else { Operation::KeyReleased(code) }]);
    }

    /// Text that has no key of its own (an IME, a phone keyboard).
    pub fn unicode(&self, text: String) {
        for c in text.chars() {
            self.apply([Operation::UnicodeKeyPressed(c), Operation::UnicodeKeyReleased(c)]);
        }
    }

    /// The pointer moved to `x, y`.
    #[wasm_bindgen(js_name = pointerMove)]
    pub fn pointer_move(&self, x: u16, y: u16) {
        self.apply([Operation::MouseMove(MousePosition { x, y })]);
    }

    /// A button (0 left, 1 middle, 2 right, as the page numbers them).
    #[wasm_bindgen(js_name = pointerButton)]
    pub fn pointer_button(&self, x: u16, y: u16, button: u8, down: bool) {
        let Some(button) = MouseButton::from_web_button(button) else { return };
        let op = if down { Operation::MouseButtonPressed(button) } else { Operation::MouseButtonReleased(button) };
        self.apply([Operation::MouseMove(MousePosition { x, y }), op]);
    }

    /// The wheel: positive away from the person (up), one notch is 120.
    pub fn wheel(&self, vertical: bool, units: i16) {
        self.apply([Operation::WheelRotations(WheelRotations { is_vertical: vertical, rotation_units: units })]);
    }

    /// Every held key and button up.
    #[wasm_bindgen(js_name = releaseAll)]
    pub fn release_all(&self) {
        let events = self.state.borrow_mut().release_all();
        self.send(events);
    }

    /// Caps, Num and Scroll Lock as they are here.
    #[wasm_bindgen(js_name = syncLocks)]
    pub fn sync_locks(&self, caps: bool, num: bool, scroll: bool) {
        self.send([ironrdp_input::synchronize_event(scroll, num, caps, false)]);
    }

    /// Text for the remote clipboard.
    pub fn clipboard(&self, text: String) {
        let _ = self.input.send(Input::Clipboard(text));
    }

    /// A picture (PNG) for the remote clipboard.
    #[wasm_bindgen(js_name = clipboardPicture)]
    pub fn clipboard_picture(&self, png: Vec<u8>) {
        let _ = self.input.send(Input::Picture(png));
    }

    /// A RemoteApp window's command: `activate`, `minimize`, `maximize`,
    /// `restore` or `close`.
    #[wasm_bindgen(js_name = windowCommand)]
    pub fn window_command(&self, window_id: u32, command: String) {
        let _ = self.input.send(Input::Window(window_id, command));
    }

    /// Ask the server to change the desktop to this size (when it can).
    pub fn resize(&self, width: u32, height: u32) {
        let _ = self.input.send(Input::Resize(width, height));
    }

    /// Sign off the connection (the remote session stays, as with mstsc).
    pub fn close(&self) {
        let _ = self.input.send(Input::Close);
    }
}

/// The page's callbacks.
struct Page {
    on_resize: Function,
    on_draw: Function,
    on_cursor: Function,
    on_clipboard: Function,
    on_event: Function,
}

impl Page {
    fn resized(&self, image: &DecodedImage) {
        let _ = self.on_resize.call2(&JsValue::NULL, &image.width().into(), &image.height().into());
    }

    fn draw(&self, image: &DecodedImage, region: &InclusiveRectangle) {
        let (w, h) = (region.width(), region.height());
        if w == 0 || h == 0 || region.right >= image.width() || region.bottom >= image.height() {
            return;
        }
        let stride = image.stride();
        let bpp = image.bytes_per_pixel();
        let data = image.data();
        let mut out = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
        for row in 0..usize::from(h) {
            let at = (usize::from(region.top) + row) * stride + usize::from(region.left) * bpp;
            out.extend_from_slice(&data[at..at + usize::from(w) * bpp]);
        }
        // The picture's alpha is not meaningful: draw it opaque.
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let args = js_sys::Array::of5(
            &region.left.into(),
            &region.top.into(),
            &w.into(),
            &h.into(),
            &Uint8ClampedArray::from(&out[..]),
        );
        let _ = self.on_draw.apply(&JsValue::NULL, &args);
    }

    fn event(&self, kind: &str, value: JsValue) {
        let _ = self.on_event.call2(&JsValue::NULL, &kind.into(), &value);
    }

    fn sound(&self, sound: sound::Sound) {
        let out = js_sys::Object::new();
        let set = |k: &str, v: JsValue| {
            let _ = js_sys::Reflect::set(&out, &k.into(), &v);
        };
        match sound {
            sound::Sound::Wave { rate, channels, data } => {
                set("type", "wave".into());
                set("rate", rate.into());
                set("channels", channels.into());
                set("data", js_sys::Uint8Array::from(&data[..]).into());
            }
            sound::Sound::Volume { left, right } => {
                set("type", "volume".into());
                set("left", (f64::from(left) / f64::from(u16::MAX)).into());
                set("right", (f64::from(right) / f64::from(u16::MAX)).into());
            }
            sound::Sound::Close => set("type", "close".into()),
        }
        self.event("sound", out.into());
    }

    fn cursor(&self, w: i32, h: u16, hot_x: u16, hot_y: u16, rgba: &[u8]) {
        let args = js_sys::Array::of5(&w.into(), &h.into(), &hot_x.into(), &hot_y.into(), &Uint8ClampedArray::from(rgba));
        let _ = self.on_cursor.apply(&JsValue::NULL, &args);
    }
}

/// What the session loop reads besides the connection.
struct Channels {
    commands: mpsc::UnboundedReceiver<Input>,
    clipboard: mpsc::UnboundedReceiver<Clip>,
    asked: Asked,
    sound: mpsc::UnboundedReceiver<sound::Sound>,
    gfx: Option<gfx::Gfx>,
    remote_app: Option<ironrdp_rail::pdu::ExecutePdu>,
}

/// The session until it ends; the reason when it was not asked to.
async fn run(
    mut framed: LocalTokioFramed<Tls>,
    result: ironrdp_connector::ConnectionResult,
    channels: Channels,
    page: &Page,
) -> Option<String> {
    let Channels { mut commands, clipboard: mut clip_rx, asked, sound: mut sound_rx, mut gfx, remote_app } = channels;
    let mut image = DecodedImage::new(PixelFormat::RgbA32, result.desktop_size.width, result.desktop_size.height);
    page.resized(&image);
    let activation_factory = result.activation_factory;
    let window_support_level = result.window_support_level;
    let mut stage: ActiveStage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    stage.set_window_support_level(window_support_level);

    // A RemoteApp: its launch waits on the channel for the server's
    // handshake; the window row is built from the windowing orders.
    let mut windows = rail::Windows::default();
    let mut rail_release: Option<f64> = None;
    if let Some(execute) = remote_app {
        match rail_messages(&mut stage, |r| r.queue_execute(execute)) {
            Ok(outputs) => {
                if let Err(e) = write_outputs(&mut framed, outputs).await {
                    return Some(e.to_string());
                }
            }
            Err(e) => return Some(e),
        }
    }

    // What we last put on the remote clipboard.
    let mut ours = Ours::default();
    let mut closing = false;
    // A session without sound has no sender: its receiver would answer None
    // at once, forever.
    let mut sound_open = true;
    let mut clip_open = true;

    loop {
        let rail_wait = rail_release.map(|at| (at - js_sys::Date::now()).max(0.0) as i32);
        let outputs: Result<Vec<ActiveStageOutput>, String> = tokio::select! {
            frame = framed.read_pdu() => match frame {
                Ok((action, payload)) => stage
                    .process(&mut image, action, &payload, framed.last_read_at())
                    .map_err(|e| format!("{e}")),
                Err(e) => {
                    if closing {
                        return None;
                    }
                    return Some(e.to_string());
                }
            },
            // Once closing, nothing more is taken (a dropped sender would
            // otherwise answer at once, forever).
            cmd = commands.recv(), if !closing => match cmd {
                None | Some(Input::Close) => {
                    closing = true;
                    stage.graceful_shutdown().map_err(|e| format!("{e}"))
                }
                Some(Input::Fast(events)) => stage.process_fastpath_input(&mut image, &events).map_err(|e| format!("{e}")),
                Some(Input::Resize(w, h)) => {
                    let (w, h) = clamp(w, h);
                    let mut out = match stage.encode_resize(u32::from(w), u32::from(h), None, None) {
                        Some(Ok(frame)) => Ok(vec![ActiveStageOutput::ResponseFrame(frame)]),
                        Some(Err(e)) => Err(format!("{e}")),
                        None => Ok(Vec::new()),
                    };
                    if let Ok(list) = out.as_mut() {
                        if let Ok(more) = rail_messages(&mut stage, |r| Ok(r.update_desktop_size(w, h))) {
                            list.extend(more);
                        }
                    }
                    out
                }
                Some(Input::Clipboard(text)) => {
                    ours = Ours::Text(text);
                    let formats = ours.formats();
                    clip_messages(&mut stage, |c| c.initiate_copy(&formats))
                }
                Some(Input::Picture(png)) => {
                    ours = Ours::picture(png);
                    let formats = ours.formats();
                    clip_messages(&mut stage, |c| c.initiate_copy(&formats))
                }
                Some(Input::Window(id, command)) => match rail::command(id, &command) {
                    Some(event) => rail_messages(&mut stage, |r| r.queue_input(event)),
                    None => Ok(Vec::new()),
                },
            },
            // The server has a few seconds to end the connection itself.
            _ = sleep(3000), if closing => return None,
            // RemoteApp: the queued launch goes out shortly after the
            // handshake, as the app sends it.
            _ = sleep(rail_wait.unwrap_or(0)), if rail_wait.is_some() && !closing => {
                rail_release = None;
                rail_messages(&mut stage, |r| r.release_queued_after_handshake())
            }
            clip = clip_rx.recv(), if clip_open && !closing => match clip {
                None => {
                    clip_open = false;
                    Ok(Vec::new())
                }
                Some(Clip::RemoteHasText) => {
                    *asked.lock().unwrap() = None;
                    clip_messages(&mut stage, |c| c.initiate_paste(ClipboardFormatId::CF_UNICODETEXT))
                }
                Some(Clip::RemoteHasPicture(format, kind)) => {
                    *asked.lock().unwrap() = Some(kind);
                    clip_messages(&mut stage, |c| c.initiate_paste(format))
                }
                Some(Clip::Wants(format)) => {
                    let response = ours.data(format).unwrap_or_else(OwnedFormatDataResponse::new_error);
                    clip_messages(&mut stage, move |c| c.submit_format_data(response))
                }
                Some(Clip::Text(text)) => {
                    let _ = page.on_clipboard.call1(&JsValue::NULL, &text.into());
                    Ok(Vec::new())
                }
                Some(Clip::Png(png)) => {
                    let _ = page.on_clipboard.call1(&JsValue::NULL, &js_sys::Uint8Array::from(&png[..]).into());
                    Ok(Vec::new())
                }
                // The server waits for our list, empty or not, before its
                // clipboard reaches us.
                Some(Clip::Ready) => {
                    let formats = ours.formats();
                    clip_messages(&mut stage, |c| c.initiate_copy(&formats))
                }
            },
            sound = sound_rx.recv(), if sound_open && !closing => {
                match sound {
                    Some(sound) => page.sound(sound),
                    None => sound_open = false,
                }
                Ok(Vec::new())
            }
        };
        let outputs = match outputs {
            Ok(o) => o,
            Err(e) => return Some(e),
        };

        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(frame) => {
                    if let Err(e) = write(&mut framed, &frame).await {
                        return (!closing).then(|| e.to_string());
                    }
                }
                ActiveStageOutput::GraphicsUpdate(region) => page.draw(&image, &region),
                ActiveStageOutput::PointerDefault => page.cursor(-1, 0, 0, 0, &[]),
                ActiveStageOutput::PointerHidden => page.cursor(0, 0, 0, 0, &[]),
                ActiveStageOutput::PointerBitmap(p) => {
                    page.cursor(i32::from(p.width), p.height, p.hotspot_x, p.hotspot_y, &p.bitmap_data)
                }
                ActiveStageOutput::WindowingOrders(orders) => {
                    if windows.apply(&orders) {
                        page.event("windows", serde_json::to_string(&windows.list()).unwrap_or_default().into());
                    }
                }
                ActiveStageOutput::DeactivateAll => {
                    // Deactivation-Reactivation: the server changes the desktop (a resize).
                    let mut activation = activation_factory.create();
                    let mut buf = ironrdp_core::WriteBuf::new();
                    loop {
                        let written = match reactivation_step(&mut framed, &mut activation, &mut buf, &mut stage, &mut image).await {
                            Ok(w) => w,
                            Err(e) => return Some(e),
                        };
                        if written.size().is_some() {
                            if let Err(e) = write(&mut framed, buf.filled()).await {
                                return Some(e.to_string());
                            }
                        }
                        if let ConnectionActivationState::Finalized {
                            desktop_size,
                            share_id,
                            enable_server_pointer,
                            pointer_software_rendering,
                            static_channel_chunk_size,
                            window_support_level,
                            ..
                        } = activation.connection_activation_state()
                        {
                            image = DecodedImage::new(PixelFormat::RgbA32, desktop_size.width, desktop_size.height);
                            page.resized(&image);
                            if !stage.reactivate(
                                activation.io_channel_id(),
                                activation.user_channel_id(),
                                share_id,
                                enable_server_pointer,
                                pointer_software_rendering,
                                static_channel_chunk_size,
                            ) {
                                return Some("invalid static channel chunk size".into());
                            }
                            stage.set_window_support_level(window_support_level);
                            if let Ok(more) =
                                rail_messages(&mut stage, |r| Ok(r.update_desktop_size(desktop_size.width, desktop_size.height)))
                            {
                                if let Err(e) = write_outputs(&mut framed, more).await {
                                    return Some(e.to_string());
                                }
                            }
                            break;
                        }
                    }
                }
                ActiveStageOutput::Terminate(reason) => {
                    return if closing { None } else { terminated(&reason.to_string()) };
                }
                ActiveStageOutput::ServerRedirection(_) => {
                    return Some("rdp_redirect".into());
                }
                _ => {}
            }
        }

        // The graphics pipeline, beside the session (see `gfx`).
        if let Some(gfx) = gfx.as_mut() {
            while let Some(event) = gfx.next() {
                let (channel_id, replies) = match gfx.handle(event).await {
                    Ok(r) => r,
                    Err(e) => return Some(format!("graphics: {e}")),
                };
                if replies.is_empty() {
                    continue;
                }
                let frame = ironrdp_dvc::encode_dvc_messages(channel_id, replies, ironrdp_svc::ChannelFlags::empty())
                    .map_err(|e| format!("{e}"))
                    .and_then(|messages| stage.encode_dvc_messages(messages).map_err(|e| format!("{e}")));
                match frame {
                    Ok(frame) => {
                        if let Err(e) = write(&mut framed, &frame).await {
                            return (!closing).then(|| e.to_string());
                        }
                    }
                    Err(e) => return Some(e),
                }
            }
            match composite_graphics_pipeline(&mut gfx.client, &mut image) {
                Ok(done) => {
                    if done.reset {
                        page.resized(&image);
                    }
                    for region in &done.regions {
                        page.draw(&image, region);
                    }
                }
                Err(e) => return Some(format!("graphics: {e}")),
            }
        }

        // RemoteApp: the handshake, and a launch that failed.
        if let Some(rail) = stage.get_svc_processor_mut::<rail::RailClient>() {
            for event in rail.take_events() {
                match event {
                    rail::RailEvent::Handshake { .. } => rail_release = Some(js_sys::Date::now() + 250.0),
                    rail::RailEvent::DesktopSynchronized { .. } | rail::RailEvent::PostHandshakeQueueReleased { .. } => {
                        rail_release = None;
                    }
                    rail::RailEvent::ExecuteResult(result) => {
                        if let Some(message) = rail::launch_error(&result) {
                            page.event("remote_app_error", message.into());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// One step of a Deactivation-Reactivation. A channel's data (sound, the
/// clipboard) may come in between the server's activation messages: it goes
/// to its channel, as during the session, instead of ending the session.
async fn reactivation_step(
    framed: &mut LocalTokioFramed<Tls>,
    activation: &mut ironrdp_connector::connection_activation::ConnectionActivationSequence,
    buf: &mut ironrdp_core::WriteBuf,
    stage: &mut ActiveStage,
    image: &mut DecodedImage,
) -> Result<ironrdp_connector::Written, String> {
    use ironrdp_connector::Sequence as _;
    loop {
        buf.clear();
        let Some(hint) = activation.next_pdu_hint() else {
            return activation.step_no_input(buf).map_err(|e| format!("{e}"));
        };
        let pdu = framed.read_by_hint(hint).await.map_err(|e| e.to_string())?;
        if let Ok(data) = ironrdp_pdu::mcs::decode_send_data_indication(&pdu) {
            if data.channel_id != activation.io_channel_id() {
                // A hiccup on a side channel is not worth the session.
                if let Ok(outputs) = stage.process(image, ironrdp_pdu::Action::X224, &pdu, None) {
                    write_outputs(framed, outputs).await.map_err(|e| e.to_string())?;
                }
                continue;
            }
        }
        return activation.step(&pdu, framed.last_read_at(), buf).map_err(|e| format!("{e}"));
    }
}

/// Run `f` on the RemoteApp channel; its messages as frames to send.
fn rail_messages(
    stage: &mut ActiveStage,
    f: impl FnOnce(&mut rail::RailClient) -> ironrdp_pdu::PduResult<ironrdp_svc::SvcProcessorMessages<rail::RailClient>>,
) -> Result<Vec<ActiveStageOutput>, String> {
    let Some(rail) = stage.get_svc_processor_mut::<rail::RailClient>() else { return Ok(Vec::new()) };
    let messages = f(rail).map_err(|e| format!("{e}"))?;
    let frame = stage.process_svc_processor_messages(messages).map_err(|e| format!("{e}"))?;
    Ok(if frame.is_empty() { Vec::new() } else { vec![ActiveStageOutput::ResponseFrame(frame)] })
}

async fn write_outputs(framed: &mut LocalTokioFramed<Tls>, outputs: Vec<ActiveStageOutput>) -> std::io::Result<()> {
    for out in outputs {
        if let ActiveStageOutput::ResponseFrame(frame) = out {
            write(framed, &frame).await?;
        }
    }
    Ok(())
}

/// A timer from the page.
async fn sleep(ms: i32) {
    let promise = Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// A server's reason to end, or nothing for an ordinary sign-off.
fn terminated(reason: &str) -> Option<String> {
    let lower = reason.to_lowercase();
    if lower.contains("logoff") || lower.contains("logged off") || lower.contains("no error") || lower.contains("disconnect") {
        // The person signed out or disconnected on the remote side.
        return None;
    }
    Some(reason.to_string())
}

async fn write(framed: &mut LocalTokioFramed<Tls>, frame: &[u8]) -> std::io::Result<()> {
    let (stream, _) = framed.get_inner_mut();
    stream.write_all(frame).await?;
    stream.flush().await
}

fn clip_messages(
    stage: &mut ActiveStage,
    f: impl FnOnce(&mut CliprdrClient) -> ironrdp_pdu::PduResult<ironrdp_cliprdr::CliprdrSvcMessages<ironrdp_cliprdr::Client>>,
) -> Result<Vec<ActiveStageOutput>, String> {
    let Some(cliprdr) = stage.get_svc_processor_mut::<CliprdrClient>() else { return Ok(Vec::new()) };
    let messages = match f(cliprdr) {
        Ok(m) => m,
        // A clipboard hiccup is not worth the session.
        Err(_) => return Ok(Vec::new()),
    };
    let frame = stage.process_svc_processor_messages(messages).map_err(|e| format!("{e}"))?;
    Ok(vec![ActiveStageOutput::ResponseFrame(frame)])
}

fn clamp(width: u32, height: u32) -> (u16, u16) {
    // Even widths only; Windows refuses odd ones in a resize.
    let w = width.clamp(200, u32::from(MAX_SIDE)) as u16 & !1;
    let h = height.clamp(200, u32::from(MAX_SIDE)) as u16;
    (w, h)
}

fn config(username: String, password: String, domain: String, width: u16, height: u16) -> ironrdp_connector::Config {
    use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
    let (width, height) = clamp(u32::from(width), u32::from(height));
    // A DOMAIN\user name splits as mstsc does.
    let (domain, username) = match username.split_once('\\') {
        Some((d, u)) if domain.is_empty() => (d.to_string(), u.to_string()),
        _ => (domain, username),
    };
    let autologon = !password.is_empty();
    ironrdp_connector::Config {
        credentials: Credentials::UsernamePassword { username, password },
        domain: (!domain.is_empty()).then_some(domain),
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: ironrdp_pdu::gcc::KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ironrdp_pdu::gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        // 32-bit lossless bitmaps: what every server can send. The newer
        // graphics pipeline needs an H.264 decoder the browser build lacks.
        bitmap: Some(ironrdp_connector::BitmapConfig {
            color_depth: 32,
            lossy_compression: false,
            codecs: ironrdp_pdu::rdp::capability_sets::client_codecs_capabilities(&[]).unwrap_or_default(),
        }),
        client_build: 0,
        client_name: "Reacher CM web".to_owned(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: MajorPlatformType::UNSPECIFIED,
        compression_type: None,
        enable_server_pointer: true,
        // Log in with the password given: a server that takes the login over
        // TLS (xrdp) shows its own login screen otherwise.
        autologon,
        enable_audio_playback: false,
        enable_audio_capture: false,
        request_data: None,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: ironrdp_pdu::gcc::RdpVersion::V5_PLUS,
        performance_flags: Default::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: Default::default(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp_pdu::rdp::capability_sets::RailSupportLevel::SUPPORTED,
    }
}

/// The session's own settings the browser follows, as the app saves them
/// (`RdpOptions`); the rest (drives, gateway...) are the app's.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Options {
    color_depth: Option<u32>,
    keyboard_layout: Option<u32>,
    performance: Option<String>,
    program: Option<String>,
    work_dir: Option<String>,
    remote_app: Option<bool>,
    app_args: Option<String>,
    admin: Option<bool>,
    /// `off`: no remote sound. Else played here.
    sound: Option<String>,
    audio_quality: Option<String>,
}

impl Options {
    /// The launch request when the session is a RemoteApp.
    fn remote_app(&self) -> Option<ironrdp_rail::pdu::ExecutePdu> {
        if self.remote_app != Some(true) {
            return None;
        }
        rail::execute(self.program.as_deref(), self.work_dir.as_deref(), self.app_args.as_deref())
    }

    /// The console (administrative) session, as the app asks for it: GCC
    /// Client Cluster Data naming session 0 ([MS-RDPBCGR] 2.2.1.3.5).
    fn cluster_data(&self) -> Option<ironrdp_pdu::gcc::ClientClusterData> {
        use ironrdp_pdu::gcc::{ClientClusterData, RedirectionFlags, RedirectionVersion};
        (self.admin == Some(true)).then(|| ClientClusterData {
            flags: RedirectionFlags::REDIRECTION_SUPPORTED | RedirectionFlags::REDIRECTED_SESSION_FIELD_VALID,
            redirection_version: RedirectionVersion::V5,
            redirected_session_id: 0,
        })
    }

    fn apply(&self, mut config: ironrdp_connector::Config) -> ironrdp_connector::Config {
        use ironrdp_pdu::rdp::client_info::PerformanceFlags;
        if self.color_depth == Some(16) {
            if let Some(bitmap) = config.bitmap.as_mut() {
                bitmap.color_depth = 16;
            }
        }
        if let Some(layout) = self.keyboard_layout.filter(|l| *l != 0) {
            config.keyboard_layout = layout;
        }
        match self.performance.as_deref() {
            Some("fast") => {
                config.performance_flags = PerformanceFlags::DISABLE_WALLPAPER
                    | PerformanceFlags::DISABLE_FULLWINDOWDRAG
                    | PerformanceFlags::DISABLE_MENUANIMATIONS
                    | PerformanceFlags::DISABLE_THEMING
                    | PerformanceFlags::DISABLE_CURSOR_SHADOW;
            }
            Some("best") => {
                config.performance_flags = PerformanceFlags::ENABLE_FONT_SMOOTHING | PerformanceFlags::ENABLE_DESKTOP_COMPOSITION;
            }
            _ => {}
        }
        // A program instead of the desktop (a RemoteApp's is started on its
        // own channel instead, see `rail`).
        if let Some(program) = self.program.as_deref().map(str::trim).filter(|p| !p.is_empty() && self.remote_app != Some(true)) {
            config.alternate_shell = program.to_string();
            if let Some(dir) = self.work_dir.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                config.work_dir = dir.to_string();
            }
        }
        config
    }
}

/// A connect error in words the page can match: a refused login is
/// `rdp_wrong_password`, a missing one `rdp_needs_password`.
fn connect_error(e: ironrdp_connector::ConnectorError) -> JsValue {
    let text = format!("{e:?} {e}");
    let lower = text.to_lowercase();
    if lower.contains("logon_failure") || lower.contains("logon failure") || lower.contains("0xc000006d") || lower.contains("logonfailure") {
        return js_err("rdp_wrong_password");
    }
    if lower.contains("credentials") && lower.contains("empty") {
        return js_err("rdp_needs_password");
    }
    js_err(e.to_string())
}

fn server_public_key(der: &[u8]) -> Result<Vec<u8>, String> {
    use x509_cert::der::Decode as _;
    let cert = x509_cert::Certificate::from_der(der).map_err(|e| format!("certificate: {e}"))?;
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(<[u8]>::to_vec)
        .ok_or_else(|| "certificate: no public key".to_string())
}

/// Kerberos would need the network; NTLM does not.
struct NoNetwork;

impl NetworkClient for NoNetwork {
    async fn send(&mut self, _: &ironrdp_connector::sspi::generator::NetworkRequest) -> ironrdp_connector::ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!("Kerberos is not available in the browser"))
    }
}

/// Text and pictures, to and from the page.
#[derive(Debug)]
struct ClipBackend {
    tx: mpsc::UnboundedSender<Clip>,
    asked: Asked,
}

impl ClipBackend {
    fn tell(&mut self, clip: Clip) {
        let _ = self.tx.send(clip);
    }
}

impl ironrdp_core::AsAny for ClipBackend {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl CliprdrBackend for ClipBackend {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {
        self.tell(Clip::Ready);
    }

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        // Text wins over a picture, as in the app.
        if formats.iter().any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT) {
            self.tell(Clip::RemoteHasText);
        } else if let Some((format, kind)) = pick_picture(formats) {
            self.tell(Clip::RemoteHasPicture(format, kind));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.tell(Clip::Wants(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            return;
        }
        let asked = self.asked.lock().unwrap().take();
        match asked {
            Some(kind) => {
                if let Some(png) = to_png(kind, response.data()) {
                    self.tell(Clip::Png(png));
                }
            }
            None => {
                if let Ok(text) = response.to_unicode_string() {
                    self.tell(Clip::Text(text.replace("\r\n", "\n")));
                }
            }
        }
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}

    fn now_ms(&self) -> u64 {
        js_sys::Date::now() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_clamped_and_even() {
        assert_eq!(clamp(1001, 700), (1000, 700));
        assert_eq!(clamp(10, 10), (200, 200));
        assert_eq!(clamp(20000, 20000), (MAX_SIDE, MAX_SIDE));
    }

    #[test]
    fn a_sign_off_is_not_an_error() {
        assert_eq!(terminated("user logoff"), None);
        assert!(terminated("server denied the connection").is_some());
    }

    #[test]
    fn saved_settings_apply_and_the_rest_is_ignored() {
        // As the app saves them: unset fields as null, and settings only the
        // app follows (sound, drives, gateway...).
        let saved = r#"{"resolution":"1920x1080","scale":null,"color_depth":16,"keyboard_layout":1029,
            "sound":"off","performance":"fast","admin":true,"program":" notepad.exe ","work_dir":"C:\\Temp",
            "drives":["/home/me"],"gateway":"gw.example.com"}"#;
        let options: Options = serde_json::from_str(saved).unwrap();
        let applied = options.apply(config("user".into(), String::new(), String::new(), 1280, 720));
        assert_eq!(applied.bitmap.as_ref().unwrap().color_depth, 16);
        assert_eq!(applied.keyboard_layout, 0x0405);
        assert!(applied.performance_flags.contains(ironrdp_pdu::rdp::client_info::PerformanceFlags::DISABLE_WALLPAPER));
        assert_eq!(applied.alternate_shell, "notepad.exe");
        assert_eq!(applied.work_dir, "C:\\Temp");

        // A RemoteApp's program is not started as the shell here.
        let app: Options = serde_json::from_str(r#"{"program":"calc.exe","remote_app":true}"#).unwrap();
        assert!(app.apply(config("u".into(), String::new(), String::new(), 1280, 720)).alternate_shell.is_empty());

        // Nothing saved: what every session gets.
        let none = Options::default().apply(config("u".into(), String::new(), String::new(), 1280, 720));
        assert_eq!(none.bitmap.as_ref().unwrap().color_depth, 32);
        assert_eq!(none.keyboard_layout, 0);
    }

    #[test]
    fn console_session_asks_for_session_zero() {
        use ironrdp_pdu::gcc::RedirectionFlags;
        let admin: Options = serde_json::from_str(r#"{"admin":true}"#).unwrap();
        let cluster = admin.cluster_data().expect("console session asked for");
        assert!(cluster.flags.contains(RedirectionFlags::REDIRECTED_SESSION_FIELD_VALID));
        assert_eq!(cluster.redirected_session_id, 0);
        assert!(Options::default().cluster_data().is_none());
        let off: Options = serde_json::from_str(r#"{"admin":false}"#).unwrap();
        assert!(off.cluster_data().is_none());
    }
}

#[cfg(test)]
mod tls_versions {
    /// Windows' RDP speaks TLS 1.2 only (no TLS 1.3), so the browser must
    /// offer 1.2 too.
    #[test]
    fn rdp_offers_tls12() {
        assert!(rustls::DEFAULT_VERSIONS.iter().any(|v| v.version == rustls::ProtocolVersion::TLSv1_2));
    }

}
