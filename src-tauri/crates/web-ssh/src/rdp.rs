//! RDP in the web app, with IronRDP like the app. The browser cannot reach
//! the server itself, so the connection is the same Link (or SSH) byte
//! stream as a terminal's, and TLS and the login (CredSSP/NLA) run here.
//!
//! Two steps, so the page can ask about the server's certificate before any
//! password is sent: `WebRdp.begin` negotiates and runs TLS, and the
//! `RdpStart` it gives back logs in with `finish`.

use std::cell::RefCell;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse,
    FormatDataRequest, FormatDataResponse, LockDataId, OwnedFormatDataResponse,
};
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
use ironrdp_session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{single_sequence_step_read, LocalTokioFramed, NetworkClient};
use js_sys::{Function, Promise, Uint8ClampedArray};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::Digest as _;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;
use tokio_rustls::client::TlsStream;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use crate::js_err;
use crate::tcp::{BoxIo, Keep, WebTcp};

type Tls = TlsStream<BoxIo>;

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
    keep: Keep,
}

enum Input {
    Fast(Vec<FastPathInputEvent>),
    Clipboard(String),
    Resize(u32, u32),
    Close,
}

/// From the clipboard channel to the session loop.
#[derive(Debug)]
enum Clip {
    /// The server has text: ask for it.
    RemoteHasText,
    /// The server asks for ours.
    WantsOurText,
    /// The server's text.
    Text(String),
    /// The channel is up: offer what we have.
    Ready,
}

#[wasm_bindgen]
impl WebRdp {
    /// Negotiate over `tcp` (used up) and run TLS. `serverName` is the host
    /// as the session names it (CredSSP checks it); the login is sent only
    /// by `RdpStart.finish`, once the page has accepted the certificate.
    /// `options` is the session's saved `rdp` settings as JSON (or empty).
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
            let config = options.apply(config(username, password, domain, width, height));
            // The browser has no local address to tell; the server only logs it.
            let client_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 33899));
            let mut connector = ClientConnector::new(config, client_addr);
            if let Some(cluster) = options.cluster_data() {
                connector = connector.with_cluster_data(cluster);
            }
            let (clip_tx, clipboard) = mpsc::unbounded_channel();
            connector.attach_static_channel(CliprdrClient::new(Box::new(ClipBackend { tx: clip_tx })));
            connector.attach_static_channel(
                DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new()))),
            );

            let mut framed = LocalTokioFramed::new(io);
            let upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector).await.map_err(connect_error)?;
            let (io, leftover) = framed.into_inner();
            if !leftover.is_empty() {
                return Err(js_err("unexpected data before TLS"));
            }
            let (tls, certificate) = tls(io, &server_name).await.map_err(js_err)?;
            let started = Started { tls, connector, upgrade, server_name, certificate, clipboard, keep };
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
    /// `onClipboard(text)` and `onClose(error or null)`.
    pub fn finish(
        &self,
        on_resize: Function,
        on_draw: Function,
        on_cursor: Function,
        on_clipboard: Function,
        on_close: Function,
    ) -> Promise {
        let started = self.inner.borrow_mut().take();
        future_to_promise(async move {
            let Started { tls, mut connector, upgrade, server_name, certificate, clipboard, keep } =
                started.ok_or_else(|| js_err("already started"))?;
            let public_key = server_public_key(&certificate).map_err(js_err)?;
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

            let (input, commands) = mpsc::unbounded_channel::<Input>();
            let page = Page { on_resize, on_draw, on_cursor, on_clipboard };
            spawn_local(async move {
                let reason = run(framed, result, commands, clipboard, &page).await;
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

    fn cursor(&self, w: i32, h: u16, hot_x: u16, hot_y: u16, rgba: &[u8]) {
        let args = js_sys::Array::of5(&w.into(), &h.into(), &hot_x.into(), &hot_y.into(), &Uint8ClampedArray::from(rgba));
        let _ = self.on_cursor.apply(&JsValue::NULL, &args);
    }
}

/// The session until it ends; the reason when it was not asked to.
async fn run(
    mut framed: LocalTokioFramed<Tls>,
    result: ironrdp_connector::ConnectionResult,
    mut commands: mpsc::UnboundedReceiver<Input>,
    mut clip_rx: mpsc::UnboundedReceiver<Clip>,
    page: &Page,
) -> Option<String> {
    let mut image = DecodedImage::new(PixelFormat::RgbA32, result.desktop_size.width, result.desktop_size.height);
    page.resized(&image);
    let activation_factory = result.activation_factory;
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

    // What we last put on the remote clipboard.
    let mut ours = String::new();
    let mut closing = false;

    loop {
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
                    match stage.encode_resize(u32::from(w), u32::from(h), None, None) {
                        Some(Ok(frame)) => Ok(vec![ActiveStageOutput::ResponseFrame(frame)]),
                        Some(Err(e)) => Err(format!("{e}")),
                        None => Ok(Vec::new()),
                    }
                }
                Some(Input::Clipboard(text)) => {
                    ours = text;
                    clip_messages(&mut stage, |c| c.initiate_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]))
                }
            },
            // The server has a few seconds to end the connection itself.
            _ = sleep(3000), if closing => return None,
            clip = clip_rx.recv(), if !closing => match clip {
                None => Ok(Vec::new()),
                Some(Clip::RemoteHasText) => clip_messages(&mut stage, |c| c.initiate_paste(ClipboardFormatId::CF_UNICODETEXT)),
                Some(Clip::WantsOurText) => {
                    let text = ours.clone();
                    clip_messages(&mut stage, move |c| c.submit_format_data(OwnedFormatDataResponse::new_unicode_string(&text)))
                }
                Some(Clip::Text(text)) => {
                    let _ = page.on_clipboard.call1(&JsValue::NULL, &text.into());
                    Ok(Vec::new())
                }
                // The server waits for our list, empty or not, before its
                // clipboard reaches us.
                Some(Clip::Ready) => {
                    let formats = if ours.is_empty() { Vec::new() } else { vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)] };
                    clip_messages(&mut stage, |c| c.initiate_copy(&formats))
                }
            },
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
                ActiveStageOutput::DeactivateAll => {
                    // Deactivation-Reactivation: the server changes the desktop (a resize).
                    let mut activation = activation_factory.create();
                    let mut buf = ironrdp_core::WriteBuf::new();
                    loop {
                        let written = match single_sequence_step_read(&mut framed, &mut activation, &mut buf).await {
                            Ok(w) => w,
                            Err(e) => return Some(format!("{e}")),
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
    }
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
/// (`RdpOptions`); the rest (sound, drives, gateway...) are the app's.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Options {
    color_depth: Option<u32>,
    keyboard_layout: Option<u32>,
    performance: Option<String>,
    program: Option<String>,
    work_dir: Option<String>,
    remote_app: Option<bool>,
    admin: Option<bool>,
}

impl Options {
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
        // A program instead of the desktop; a RemoteApp needs the app's
        // window handling, so the browser shows the desktop for one.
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

/// TLS to the server, accepting any certificate (the page decides about
/// it, as the app does); the certificate comes back.
async fn tls(io: BoxIo, server_name: &str) -> std::io::Result<(Tls, Vec<u8>)> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate { seen: seen.clone(), provider }))
        .with_no_client_auth();
    // CredSSP binds to this TLS session; resumption would break it.
    config.resumption = rustls::client::Resumption::disabled();
    let name = rustls::pki_types::ServerName::try_from(server_name.to_string())
        .unwrap_or_else(|_| rustls::pki_types::ServerName::try_from("rdp-server").expect("static name"));
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, io)
        .await
        .map_err(|e| std::io::Error::other(format!("TLS: {e}")))?;
    let certificate = std::mem::take(&mut *seen.lock().unwrap());
    if certificate.is_empty() {
        return Err(std::io::Error::other("the server sent no certificate"));
    }
    Ok((stream, certificate))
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

/// Takes any certificate and keeps it for the page to decide on; the
/// handshake must still be signed by that certificate's key.
#[derive(Debug)]
struct AnyCertificate {
    seen: Arc<Mutex<Vec<u8>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.seen.lock().unwrap() = end_entity.to_vec();
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Kerberos would need the network; NTLM does not.
struct NoNetwork;

impl NetworkClient for NoNetwork {
    async fn send(&mut self, _: &ironrdp_connector::sspi::generator::NetworkRequest) -> ironrdp_connector::ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!("Kerberos is not available in the browser"))
    }
}

/// Text only, to and from the page.
#[derive(Debug)]
struct ClipBackend {
    tx: mpsc::UnboundedSender<Clip>,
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
        if formats.iter().any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT) {
            self.tell(Clip::RemoteHasText);
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        if request.format == ClipboardFormatId::CF_UNICODETEXT {
            self.tell(Clip::WantsOurText);
        }
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            return;
        }
        if let Ok(text) = response.to_unicode_string() {
            self.tell(Clip::Text(text.replace("\r\n", "\n")));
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
