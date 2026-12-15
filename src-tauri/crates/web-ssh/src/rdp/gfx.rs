//! The graphics pipeline (MS-RDPEGFX) in the browser, with its H.264 (AVC420
//! and AVC444) decoded by the browser's own decoder (WebCodecs).
//!
//! IronRDP's pipeline client asks its H.264 decoder for each picture and
//! waits for the answer, but a browser decodes asynchronously. So the
//! pipeline runs beside the session, as `ironrdp_session::composite_graphics_pipeline`
//! describes: a stand-in on the channel (`GfxGate`) only queues what the
//! server sends; the session loop then reads each message itself, has the
//! page decode every H.264 picture in it (in order, awaiting each), and only
//! then hands the message to the pipeline, whose decoder takes those
//! pictures from a queue (`Ready`). The rest (surfaces, caches, the other
//! formats, frame acknowledgements) is IronRDP's, as in the app.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use ironrdp_core::{decode_cursor, Decode as _, ReadCursor};
use ironrdp_dvc::{DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::decode::{DecoderError, DecoderResult, DecodedFrame, H264Decoder, Yuv420Frame};
use ironrdp_egfx::pdu::{Avc420BitmapStream, Avc444BitmapStream, Codec1Type, Encoding, GfxPdu};
use ironrdp_graphics::zgfx;
use ironrdp_pdu::PduResult;
use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

/// What the server sent on the graphics channel, in order.
#[derive(Debug)]
pub(super) enum Event {
    Start(u32),
    Data(u32, Vec<u8>),
    Close(u32),
}

type Queue = Arc<Mutex<VecDeque<Event>>>;

/// The channel's stand-in: it only queues (see the module docs).
#[derive(Debug)]
pub(super) struct GfxGate {
    queue: Queue,
}

ironrdp_core::impl_as_any!(GfxGate);

impl DvcProcessor for GfxGate {
    fn channel_name(&self) -> &str {
        ironrdp_egfx::CHANNEL_NAME
    }

    fn start(&mut self, channel_id: u32) -> PduResult<Vec<DvcMessage>> {
        self.queue.lock().unwrap().push_back(Event::Start(channel_id));
        Ok(Vec::new())
    }

    fn process(&mut self, channel_id: u32, payload: &[u8]) -> PduResult<Vec<DvcMessage>> {
        self.queue.lock().unwrap().push_back(Event::Data(channel_id, payload.to_vec()));
        Ok(Vec::new())
    }

    fn close(&mut self, channel_id: u32) {
        self.queue.lock().unwrap().push_back(Event::Close(channel_id));
    }
}

impl DvcClientProcessor for GfxGate {}

/// A picture the page decoded, for the pipeline's decoder to take. The
/// input's length and hash tell which call it answers.
struct Picture {
    len: usize,
    hash: u64,
    frame: Result<Yuv420Frame, String>,
}

type Pictures = Arc<Mutex<VecDeque<Picture>>>;

/// The pipeline's H.264 decoder: hands out what the page decoded.
struct Ready {
    pictures: Pictures,
}

impl H264Decoder for Ready {
    fn decode(&mut self, _data: &[u8]) -> DecoderResult<DecodedFrame> {
        Err(DecoderError::msg("only YUV planes"))
    }

    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let (len, hash) = (data.len(), hash(data));
        let mut pictures = self.pictures.lock().unwrap();
        // Calls the pipeline skipped (an unknown surface, say) leave their
        // pictures behind; this one's comes after them.
        while let Some(picture) = pictures.pop_front() {
            if picture.len == len && picture.hash == hash {
                return picture.frame.map_err(DecoderError::msg);
            }
        }
        Err(DecoderError::msg("picture not decoded"))
    }

    fn supports_yuv420(&self) -> bool {
        true
    }
}

/// FNV-1a: enough to tell pictures of one message apart.
fn hash(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// What the pipeline advertises: IronRDP's list, or as a thin client (the
/// app's "older picture formats": AVC420, ClearCodec, planar only).
struct Handler {
    thin_client: bool,
}

struct Upstream;
impl GraphicsPipelineHandler for Upstream {}

impl GraphicsPipelineHandler for Handler {
    fn capabilities(&self) -> Vec<ironrdp_egfx::pdu::CapabilitySet> {
        use ironrdp_egfx::pdu::{CapabilitiesV81Flags, CapabilitiesV8Flags, CapabilitySet};
        if !self.thin_client {
            return Upstream.capabilities();
        }
        vec![
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::AVC420_ENABLED | CapabilitiesV81Flags::SMALL_CACHE | CapabilitiesV81Flags::THIN_CLIENT,
            },
            CapabilitySet::V8 { flags: CapabilitiesV8Flags::SMALL_CACHE | CapabilitiesV8Flags::THIN_CLIENT },
        ]
    }
}

/// Where pictures are decoded: the page (`PageDecoder`), or a stand-in in
/// tests.
pub(super) trait Decoder {
    fn decode<'a>(&'a self, surface: u16, data: &'a [u8]) -> Pin<Box<dyn Future<Output = Result<Yuv420Frame, String>> + 'a>>;
    /// End a surface's stream (-1: every surface's).
    fn reset(&self, surface: i32);
}

/// The page's H.264 decoder (`web/src/lib/h264.ts`): `decode(surface,
/// data)` resolves to the picture's planes or null, `reset(surface)` (-1:
/// every surface) ends a stream.
pub(super) struct PageDecoder {
    decode: Function,
    reset: Function,
}

impl PageDecoder {
    pub(super) fn from_js(value: &JsValue) -> Option<Self> {
        if value.is_null() || value.is_undefined() {
            return None;
        }
        let get = |name: &str| Reflect::get(value, &name.into()).ok()?.dyn_into::<Function>().ok();
        Some(Self { decode: get("decode")?, reset: get("reset")? })
    }

    async fn decode_planes(&self, surface: u16, data: &[u8]) -> Result<Yuv420Frame, String> {
        let promise = self
            .decode
            .call2(&JsValue::NULL, &surface.into(), &Uint8Array::from(data))
            .map_err(|e| format!("{e:?}"))?
            .dyn_into::<Promise>()
            .map_err(|_| "decode: no promise".to_string())?;
        let out = JsFuture::from(promise).await.map_err(|e| format!("{e:?}"))?;
        if out.is_null() || out.is_undefined() {
            return Err("the browser could not decode the picture".into());
        }
        planes(&out.unchecked_into())
    }
}

impl Decoder for PageDecoder {
    fn decode<'a>(&'a self, surface: u16, data: &'a [u8]) -> Pin<Box<dyn Future<Output = Result<Yuv420Frame, String>> + 'a>> {
        Box::pin(self.decode_planes(surface, data))
    }

    fn reset(&self, surface: i32) {
        let _ = self.reset.call1(&JsValue::NULL, &surface.into());
    }
}

fn planes(out: &Object) -> Result<Yuv420Frame, String> {
    let num = |k: &str| Reflect::get(out, &k.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    let bytes = |k: &str| {
        Reflect::get(out, &k.into()).ok().and_then(|v| v.dyn_into::<Uint8Array>().ok()).map(|a| a.to_vec()).unwrap_or_default()
    };
    let (width, height) = (u16::try_from(num("width")).map_err(|e| e.to_string())?, u16::try_from(num("height")).map_err(|e| e.to_string())?);
    Yuv420Frame::new(width, height, bytes("y"), num("yStride"), bytes("u"), bytes("v"), num("uvStride")).map_err(|e| e.to_string())
}

/// The pipeline, run by the session loop.
pub(super) struct Gfx {
    queue: Queue,
    pub(super) client: GraphicsPipelineClient,
    zgfx: zgfx::Decompressor,
    buf: Vec<u8>,
    pictures: Pictures,
    page: Option<Box<dyn Decoder>>,
}

impl Gfx {
    /// The pipeline and its stand-in for the channel. With no `page`
    /// decoder, no H.264 is advertised (the other formats still are).
    pub(super) fn new(page: Option<Box<dyn Decoder>>, thin_client: bool) -> (Self, GfxGate) {
        let queue = Queue::default();
        let pictures = Pictures::default();
        let decoder = |pictures: &Pictures| Box::new(Ready { pictures: pictures.clone() }) as Box<dyn H264Decoder>;
        let mut client = GraphicsPipelineClient::new(Box::new(Handler { thin_client }), page.as_ref().map(|_| decoder(&pictures)));
        if page.is_some() {
            let shared = pictures.clone();
            client = client.with_h264_decoder_factory(Box::new(move || Some(decoder(&shared))));
        }
        let gfx = Self { queue: queue.clone(), client, zgfx: zgfx::Decompressor::new(), buf: Vec::new(), pictures, page };
        (gfx, GfxGate { queue })
    }

    /// The next thing the server sent, if any.
    pub(super) fn next(&self) -> Option<Event> {
        self.queue.lock().unwrap().pop_front()
    }

    /// Handle one event; the channel's replies come back with its id.
    pub(super) async fn handle(&mut self, event: Event) -> PduResult<(u32, Vec<DvcMessage>)> {
        match event {
            Event::Start(id) => Ok((id, self.client.start(id)?)),
            Event::Close(id) => {
                self.client.close(id);
                if let Some(page) = &self.page {
                    page.reset(-1);
                }
                self.zgfx = zgfx::Decompressor::new();
                Ok((id, Vec::new()))
            }
            Event::Data(id, payload) => {
                if self.page.is_some() {
                    self.predecode(&payload).await;
                }
                let replies = self.client.process(id, &payload);
                self.pictures.lock().unwrap().clear();
                Ok((id, replies?))
            }
        }
    }

    /// Decode this message's H.264 pictures, in order, ahead of the
    /// pipeline. The pipeline decompresses the message itself too, so this
    /// keeps a decompressor of its own in step with it.
    async fn predecode(&mut self, payload: &[u8]) {
        self.buf.clear();
        if self.zgfx.decompress(payload, &mut self.buf).is_err() {
            return;
        }
        let Some(page) = &self.page else { return };
        let mut cursor = ReadCursor::new(&self.buf);
        let mut pdus = Vec::new();
        while !cursor.is_empty() {
            match decode_cursor::<GfxPdu>(&mut cursor) {
                Ok(pdu) => pdus.push(pdu),
                Err(_) => break,
            }
        }
        for pdu in pdus {
            match pdu {
                GfxPdu::ResetGraphics(_) => page.reset(-1),
                GfxPdu::CreateSurface(p) => page.reset(i32::from(p.surface_id)),
                GfxPdu::DeleteSurface(p) => page.reset(i32::from(p.surface_id)),
                GfxPdu::WireToSurface1(p) => {
                    for data in h264_streams(p.codec_id, &p.bitmap_data) {
                        let frame = page.decode(p.surface_id, data).await;
                        self.pictures.lock().unwrap().push_back(Picture { len: data.len(), hash: hash(data), frame });
                    }
                }
                _ => {}
            }
        }
    }
}

/// The H.264 pictures a surface command carries, in the order the pipeline
/// decodes them (AVC444: the main view, then the auxiliary one).
fn h264_streams(codec: Codec1Type, bitmap: &[u8]) -> Vec<&[u8]> {
    let mut cursor = ReadCursor::new(bitmap);
    match codec {
        Codec1Type::Avc420 => Avc420BitmapStream::decode(&mut cursor).map(|s| vec![s.data]).unwrap_or_default(),
        Codec1Type::Avc444 | Codec1Type::Avc444v2 => match Avc444BitmapStream::decode(&mut cursor) {
            Ok(s) if s.encoding == Encoding::LUMA || s.encoding == Encoding::CHROMA => vec![s.stream1.data],
            Ok(s) => std::iter::once(s.stream1.data).chain(s.stream2.map(|s| s.data)).collect(),
            Err(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(data: &[u8], tag: u8) -> Picture {
        let frame = Yuv420Frame::new(2, 2, vec![tag; 4], 2, vec![tag; 1], vec![tag; 1], 1).map_err(|e| e.to_string());
        Picture { len: data.len(), hash: hash(data), frame }
    }

    #[test]
    fn each_call_gets_its_own_picture_and_skipped_ones_are_dropped() {
        let pictures = Pictures::default();
        pictures.lock().unwrap().extend([picture(b"one", 1), picture(b"two", 2), picture(b"three", 3)]);
        let mut ready = Ready { pictures: pictures.clone() };
        assert!(ready.supports_yuv420());
        // "one" was never asked for (the pipeline dropped that command).
        assert!(ready.decode_yuv420(b"two").is_ok());
        assert_eq!(pictures.lock().unwrap().len(), 1);
        assert!(ready.decode_yuv420(b"three").is_ok());
        assert!(ready.decode_yuv420(b"four").is_err(), "nothing decoded for it");
    }

    #[test]
    fn a_failed_picture_is_an_error_for_the_pipeline() {
        let pictures = Pictures::default();
        pictures.lock().unwrap().push_back(Picture { len: 3, hash: hash(b"bad"), frame: Err("no".into()) });
        let mut ready = Ready { pictures };
        assert!(ready.decode_yuv420(b"bad").is_err());
    }

    #[test]
    fn non_h264_commands_carry_no_pictures() {
        assert!(h264_streams(Codec1Type::Planar, &[0; 16]).is_empty());
        assert!(h264_streams(Codec1Type::Avc420, &[]).is_empty(), "a broken stream is left to the pipeline");
    }

    /// Decodes every picture to one grey, and counts calls.
    struct Grey {
        calls: std::cell::Cell<usize>,
    }

    impl Decoder for Grey {
        fn decode<'a>(&'a self, _surface: u16, data: &'a [u8]) -> Pin<Box<dyn Future<Output = Result<Yuv420Frame, String>> + 'a>> {
            self.calls.set(self.calls.get() + 1);
            let bad = data == b"undecodable";
            Box::pin(async move {
                if bad {
                    return Err("no".into());
                }
                Yuv420Frame::new(16, 16, vec![200; 256], 16, vec![128; 64], vec![128; 64], 8).map_err(|e| e.to_string())
            })
        }
        fn reset(&self, _surface: i32) {}
    }

    fn message(pdus: Vec<GfxPdu>) -> Vec<u8> {
        let mut raw = Vec::new();
        for pdu in pdus {
            raw.extend(ironrdp_core::encode_vec(&pdu).unwrap());
        }
        zgfx::wrap_uncompressed(&raw)
    }

    fn avc420(data: &[u8]) -> GfxPdu {
        use ironrdp_egfx::pdu::{encode_avc420_bitmap_stream, Avc420Region, PixelFormat, WireToSurface1Pdu};
        use ironrdp_pdu::geometry::ExclusiveRectangle;
        let region = Avc420Region { left: 0, top: 0, right: 16, bottom: 16, quantization_parameter: 22, quality: 100 };
        GfxPdu::WireToSurface1(WireToSurface1Pdu {
            surface_id: 1,
            codec_id: Codec1Type::Avc420,
            pixel_format: PixelFormat::XRgb,
            destination_rectangle: ExclusiveRectangle { left: 0, top: 0, right: 16, bottom: 16 },
            bitmap_data: encode_avc420_bitmap_stream(&[region], data),
        })
    }

    #[test]
    fn h264_pictures_decoded_ahead_reach_the_picture() {
        use ironrdp_egfx::pdu::{
            CapabilitiesConfirmPdu, CapabilitiesV81Flags, CapabilitySet, CreateSurfacePdu, EndFramePdu, MapSurfaceToOutputPdu,
            PixelFormat, ResetGraphicsPdu, StartFramePdu, Timestamp,
        };
        let grey = Grey { calls: Default::default() };
        let (mut gfx, mut gate) = Gfx::new(Some(Box::new(grey)), true);
        // The stand-in only queues.
        assert!(gate.start(7).unwrap().is_empty());
        let event = gfx.next().unwrap();
        let (id, advertised) = futures::executor::block_on(gfx.handle(event)).unwrap();
        assert_eq!((id, advertised.len()), (7, 1), "capabilities advertised on the channel's id");

        let frame = |id| Timestamp { milliseconds: 0, seconds: 0, minutes: 0, hours: id };
        let payload = message(vec![
            GfxPdu::CapabilitiesConfirm(CapabilitiesConfirmPdu::from_typed(&CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::AVC420_ENABLED | CapabilitiesV81Flags::SMALL_CACHE,
            })),
            GfxPdu::ResetGraphics(ResetGraphicsPdu { width: 32, height: 32, monitors: Vec::new() }),
            GfxPdu::CreateSurface(CreateSurfacePdu { surface_id: 1, width: 16, height: 16, pixel_format: PixelFormat::XRgb }),
            GfxPdu::MapSurfaceToOutput(MapSurfaceToOutputPdu { surface_id: 1, output_origin_x: 8, output_origin_y: 8 }),
            GfxPdu::StartFrame(StartFramePdu { timestamp: frame(0), frame_id: 1 }),
            avc420(b"undecodable"),
            avc420(b"\0\0\0\x01picture"),
            GfxPdu::EndFrame(EndFramePdu { frame_id: 1 }),
        ]);
        assert!(gate.process(7, &payload).unwrap().is_empty());
        let event = gfx.next().unwrap();
        let (_, replies) = futures::executor::block_on(gfx.handle(event)).unwrap();
        assert_eq!(replies.len(), 1, "the frame is acknowledged");
        assert!(gfx.next().is_none());

        let mut image = ironrdp_session::image::DecodedImage::new(ironrdp_graphics::image_processing::PixelFormat::RgbA32, 8, 8);
        let done = ironrdp_session::composite_graphics_pipeline(&mut gfx.client, &mut image).unwrap();
        assert!(done.reset);
        assert_eq!((image.width(), image.height()), (32, 32));
        assert!(!done.regions.is_empty());
        // The surface sits at 8,8: grey there, nothing at the corner.
        let px = |x: usize, y: usize| image.data()[(y * 32 + x) * 4];
        assert!(px(10, 10) > 150, "decoded grey drawn: {}", px(10, 10));
        assert_eq!(px(0, 0), 0);
    }

    #[test]
    fn thin_client_keeps_to_the_older_formats() {
        let caps = Handler { thin_client: true }.capabilities();
        assert_eq!(caps.len(), 2);
        assert!(Handler { thin_client: false }.capabilities().len() > 2);
    }
}
