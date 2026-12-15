//! Remote sound (MS-RDPEA over RDPSND), played by the page with Web Audio.
//!
//! The channel's backend must be `Send`, so it only forwards what the server
//! sends to the session loop, which hands it to the page. Plain 16-bit PCM
//! only: the page plays it as it comes, with nothing to decode.

use std::borrow::Cow;

use ironrdp_rdpsnd::client::RdpsndClientHandler;
use ironrdp_rdpsnd::pdu::{AudioFormat, PitchPdu, QualityMode, VolumePdu, WaveFormat};
use ironrdp_pdu::gcc::{ChannelName, ChannelOptions};
use ironrdp_pdu::PduResult;
use ironrdp_svc::{SvcClientProcessor, SvcMessage, SvcProcessor};
use tokio::sync::mpsc;

/// For the page.
#[derive(Debug, PartialEq)]
pub(super) enum Sound {
    /// Interleaved 16-bit little-endian samples.
    Wave { rate: u32, channels: u16, data: Vec<u8> },
    /// The remote's volume, 0..=0xFFFF each side.
    Volume { left: u16, right: u16 },
    /// Playback stopped (or formats are being agreed again).
    Close,
}

#[derive(Debug)]
pub(super) struct Backend {
    tx: mpsc::UnboundedSender<Sound>,
    formats: Vec<AudioFormat>,
}

impl Backend {
    pub(super) fn new(tx: mpsc::UnboundedSender<Sound>) -> Self {
        let pcm = |rate: u32, channels: u16| AudioFormat {
            format: WaveFormat::PCM,
            n_channels: channels,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * u32::from(channels) * 2,
            n_block_align: channels * 2,
            bits_per_sample: 16,
            data: None,
        };
        Self { tx, formats: vec![pcm(48_000, 2), pcm(44_100, 2), pcm(22_050, 2)] }
    }
}

impl RdpsndClientHandler for Backend {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn wave(&mut self, format: &AudioFormat, _ts: u32, data: Cow<'_, [u8]>) {
        let _ = self.tx.send(Sound::Wave { rate: format.n_samples_per_sec, channels: format.n_channels, data: data.into_owned() });
    }

    fn set_volume(&mut self, volume: VolumePdu) {
        let _ = self.tx.send(Sound::Volume { left: volume.volume_left, right: volume.volume_right });
    }

    fn set_pitch(&mut self, _pitch: PitchPdu) {}

    fn close(&mut self) {
        let _ = self.tx.send(Sound::Close);
    }
}

/// The `rdpsnd` channel announced initialized and encrypted, as mstsc and
/// the app announce it: a Windows host was seen to join a channel announced
/// without those options and then never send a byte on it.
#[derive(Debug)]
pub(super) struct Announced(pub(super) ironrdp_rdpsnd::client::Rdpsnd);

ironrdp_core::impl_as_any!(Announced);

impl SvcProcessor for Announced {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }

    fn compression_condition(&self) -> ironrdp_svc::CompressionCondition {
        self.0.compression_condition()
    }

    fn channel_options(&self) -> ChannelOptions {
        ChannelOptions::INITIALIZED | ChannelOptions::ENCRYPT_RDP
    }

    fn max_message_size(&self) -> Option<usize> {
        self.0.max_message_size()
    }

    fn message_context(&self) -> Option<u64> {
        self.0.message_context()
    }

    fn start(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.start()
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process(payload)
    }

    fn process_with_context(&mut self, context: u64, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process_with_context(context, payload)
    }
}

impl SvcClientProcessor for Announced {}

/// The sound channel: plays here, at the session's Audio quality, its
/// blocks timed by the page's clock.
pub(super) fn channel(tx: mpsc::UnboundedSender<Sound>, quality_setting: Option<&str>) -> Announced {
    let mut rdpsnd = ironrdp_rdpsnd::client::Rdpsnd::new(Box::new(Backend::new(tx)))
        .with_clock(Box::new(|| std::time::Duration::from_secs_f64(js_sys::Date::now() / 1000.0)));
    if let Some(mode) = quality(quality_setting) {
        rdpsnd = rdpsnd.with_quality_mode(mode);
    }
    Announced(rdpsnd)
}

/// The session's Audio quality, as the app maps it.
pub(super) fn quality(setting: Option<&str>) -> Option<QualityMode> {
    match setting {
        Some("dynamic") => Some(QualityMode::Dynamic),
        Some("medium") => Some(QualityMode::Medium),
        Some("high") => Some(QualityMode::High),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_only_and_waves_reach_the_loop() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut backend = Backend::new(tx);
        assert!(backend.get_formats().iter().all(|f| f.format == WaveFormat::PCM && f.bits_per_sample == 16));
        let format = backend.get_formats()[0].clone();
        backend.wave(&format, 0, Cow::Borrowed(&[1, 2, 3, 4]));
        backend.close();
        assert_eq!(rx.try_recv().unwrap(), Sound::Wave { rate: 48_000, channels: 2, data: vec![1, 2, 3, 4] });
        assert_eq!(rx.try_recv().unwrap(), Sound::Close);
        assert_eq!(quality(Some("medium")), Some(QualityMode::Medium));
        assert_eq!(quality(None), None);
    }
}
