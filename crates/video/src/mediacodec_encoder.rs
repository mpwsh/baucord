//! Android's H.264 encoder through the NDK (`AMediaCodec`), for the
//! phone's own camera: what `FFmpeg` is on the desktops.
//!
//! One `video/avc` codec in synchronous mode, fed byte buffers: the
//! picture has been turned upright on the way (`crate::upright`), which
//! an input Surface could not do without a GL pass.
//!
//! Encoders differ in the layouts they take. The two fixed ones are
//! tried in turn, semi-planar first; which one it opened with, its
//! stride and its slice height are read back from the codec. One that
//! refuses the picture's own size is tried again at whole macroblocks,
//! a few pixels narrower.
//!
//! Every keyframe goes out with its parameter sets in front: a viewer
//! who joins in the middle starts from one.

use std::time::{Duration, Instant};

use log::{debug, info};
use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;

use crate::upright::{rgba_to_yuv_into, Fit, PHONE_FPS};
use crate::yuv::Yuv420Layout;
use crate::{
    annexb, CodecError, EncodedFrame, EncoderPreference, Frame, PixelFormat, Quality, VideoEncoder,
};

const MIME: &str = "video/avc";
/// `COLOR_FormatYUV420SemiPlanar` (NV12) and `COLOR_FormatYUV420Planar`
/// (I420).
const SEMI_PLANAR: i32 = 21;
const PLANAR: i32 = 19;
/// `BITRATE_MODE_CBR`: a call's uplink has no room for a burst.
const BITRATE_MODE_CBR: i32 = 2;
/// Seconds between keyframes nobody asked for. A viewer who needs one
/// asks.
const KEYFRAME_EVERY_S: i32 = 10;
/// `COLOR_STANDARD_BT709`, `COLOR_RANGE_LIMITED`, `COLOR_TRANSFER_SDR_VIDEO`:
/// what `rgba_to_yuv_into` writes.
const COLOR_STANDARD_BT709: i32 = 1;
const COLOR_RANGE_LIMITED: i32 = 2;
const COLOR_TRANSFER_SDR: i32 = 3;
/// `AMEDIACODEC_BUFFER_FLAG_KEY_FRAME` / `_CODEC_CONFIG`.
const FLAG_KEY_FRAME: u32 = 1;
const FLAG_CODEC_CONFIG: u32 = 2;

const INPUT_WAIT: Duration = Duration::from_millis(10);
/// How long to wait for the access unit of the picture just fed. A
/// hardware encoder takes a few milliseconds; one that takes longer
/// gives it with the next picture.
const OUTPUT_WAIT: Duration = Duration::from_millis(15);

struct Session {
    codec: MediaCodec,
    /// The size the pictures come in, and the part of it encoded.
    source: (u32, u32),
    layout: Yuv420Layout,
    /// SPS and PPS, as the codec gave them.
    parameter_sets: Vec<u8>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.codec.stop();
    }
}

pub struct MediaCodecEncoder {
    quality: Quality,
    bitrate_scale_pct: u32,
    session: Option<Session>,
    /// The bitrate the session runs at.
    bitrate: u32,
    want_keyframe: bool,
    in_flight: usize,
    /// Cut to whole macroblocks, where the codec needs it.
    cut: Vec<u8>,
    fitted: Fit,
}

// SAFETY: as `MediaCodecDecoder`: the codec has no thread affinity, and
// the encoder is used by one thread at a time.
unsafe impl Send for MediaCodecEncoder {}

impl MediaCodecEncoder {
    /// # Errors
    /// The phone has no H.264 encoder.
    pub fn new_with(
        quality: Quality,
        _preference: EncoderPreference,
        _skip: &[&str],
    ) -> Result<Self, CodecError> {
        // Looked for, then let go: the codec opens at the first
        // picture's size.
        if MediaCodec::from_encoder_type(MIME).is_none() {
            return Err(CodecError::NoEncoder(MIME.into()));
        }
        Ok(Self {
            quality,
            bitrate_scale_pct: 100,
            session: None,
            bitrate: 0,
            want_keyframe: false,
            in_flight: 0,
            cut: Vec::new(),
            fitted: Fit::default(),
        })
    }

    /// For the log and the telemetry, as `FFmpeg` names its own.
    #[must_use]
    pub fn encoder_name(&self) -> &'static str {
        "h264_mediacodec"
    }

    fn wanted_bitrate(&self) -> u32 {
        self.quality.scaled_bitrate(self.bitrate_scale_pct)
    }

    /// A codec for `source`, in the first layout and size it takes.
    fn open(source: (u32, u32), bitrate: u32) -> Result<Session, CodecError> {
        let whole = (source.0 / 2 * 2, source.1 / 2 * 2);
        let blocks = (source.0 / 16 * 16, source.1 / 16 * 16);
        let mut refused = Vec::new();
        for (w, h) in [whole, blocks] {
            if w == 0 || h == 0 {
                continue;
            }
            for color in [SEMI_PLANAR, PLANAR] {
                match Self::try_open(source, (w, h), color, bitrate) {
                    Ok(session) => return Ok(session),
                    Err(e) => refused.push(format!("{w}x{h} layout {color}: {e}")),
                }
            }
            if blocks == whole {
                break;
            }
        }
        Err(CodecError::EncoderInit(refused.join("; ")))
    }

    fn try_open(
        source: (u32, u32),
        (width, height): (u32, u32),
        color: i32,
        bitrate: u32,
    ) -> Result<Session, String> {
        let codec = MediaCodec::from_encoder_type(MIME).ok_or("no encoder")?;
        let mut format = MediaFormat::new();
        format.set_str("mime", MIME);
        format.set_i32("width", width as i32);
        format.set_i32("height", height as i32);
        format.set_i32("color-format", color);
        format.set_i32("bitrate", bitrate as i32);
        format.set_i32("bitrate-mode", BITRATE_MODE_CBR);
        format.set_i32("frame-rate", PHONE_FPS as i32);
        format.set_i32("i-frame-interval", KEYFRAME_EVERY_S);
        // Real time, one picture in, one out.
        format.set_i32("priority", 0);
        format.set_i32("latency", 1);
        format.set_i32("max-bframes", 0);
        format.set_i32("color-standard", COLOR_STANDARD_BT709);
        format.set_i32("color-range", COLOR_RANGE_LIMITED);
        format.set_i32("color-transfer", COLOR_TRANSFER_SDR);
        codec
            .configure(&format, None, MediaCodecDirection::Encoder)
            .map_err(|e| format!("configure: {e}"))?;
        codec.start().map_err(|e| format!("start: {e}"))?;
        // What it wants its input to look like: rows may be padded.
        let input = codec.input_format();
        let or = |key: &str, least: u32| {
            input
                .i32(key)
                .and_then(|v| u32::try_from(v).ok())
                .map_or(least, |v| v.max(least)) as usize
        };
        let (stride, slice) = (or("stride", width), or("slice-height", height));
        let layout = match input.i32("color-format").unwrap_or(color) {
            PLANAR => Yuv420Layout::planar(width, height, stride, slice),
            _ => Yuv420Layout::semi_planar(width, height, stride, slice),
        };
        info!(
            "MediaCodec {}: encoding {width}x{height} at {} kbit/s, layout {color}, rows of {stride}×{slice}",
            codec.name().unwrap_or_else(|_| "?".into()),
            bitrate / 1000
        );
        Ok(Session {
            codec,
            source,
            layout,
            parameter_sets: Vec::new(),
        })
    }

    /// The picture as the session encodes it: itself, or its middle
    /// where the codec needs whole macroblocks.
    fn cut_to<'a>(frame: &'a Frame, layout: &Yuv420Layout, cut: &'a mut Vec<u8>) -> &'a [u8] {
        let (w, h) = (layout.width as usize, layout.height as usize);
        let (from_w, from_h) = (frame.width as usize, frame.height as usize);
        if (w, h) == (from_w, from_h) {
            return &frame.data;
        }
        let (left, top) = ((from_w - w) / 2 * 4, (from_h - h) / 2);
        cut.clear();
        for row in frame.data.chunks_exact(from_w * 4).skip(top).take(h) {
            cut.extend_from_slice(&row[left..left + w * 4]);
        }
        cut
    }

    /// Everything the codec has finished, waiting up to `wait` for the
    /// first of it.
    fn collect(&mut self, wait: Duration) -> Result<Vec<EncodedFrame>, CodecError> {
        let Some(session) = self.session.as_mut() else {
            return Ok(Vec::new());
        };
        let failed = |e: ndk::media_error::MediaError| CodecError::Encode(e.to_string());
        let mut out = Vec::new();
        let mut wait = wait;
        loop {
            let buffer = match session.codec.dequeue_output_buffer(wait).map_err(failed)? {
                DequeuedOutputBufferInfoResult::Buffer(b) => b,
                DequeuedOutputBufferInfoResult::TryAgainLater => break,
                DequeuedOutputBufferInfoResult::OutputFormatChanged
                | DequeuedOutputBufferInfoResult::OutputBuffersChanged => continue,
            };
            let info = *buffer.info();
            let start = usize::try_from(info.offset()).unwrap_or(0);
            let len = usize::try_from(info.size()).unwrap_or(0);
            let bytes = buffer
                .buffer()
                .get(start..start + len)
                .unwrap_or_default()
                .to_vec();
            session
                .codec
                .release_output_buffer(buffer, false)
                .map_err(failed)?;
            if info.flags() & FLAG_CODEC_CONFIG != 0 {
                session.parameter_sets = bytes;
                continue;
            }
            if bytes.is_empty() {
                continue;
            }
            wait = Duration::ZERO;
            self.in_flight = self.in_flight.saturating_sub(1);
            let is_keyframe = info.flags() & FLAG_KEY_FRAME != 0;
            out.push(EncodedFrame {
                data: if is_keyframe {
                    with_parameter_sets(&session.parameter_sets, bytes)
                } else {
                    bytes
                },
                timestamp_ms: u64::try_from(info.presentation_time_us() / 1000).unwrap_or(0),
                is_keyframe,
                width: session.layout.width,
                height: session.layout.height,
            });
        }
        Ok(out)
    }

    /// Feeds `frame`; `false` when the codec had no room for it.
    fn feed(&mut self, frame: &Frame) -> Result<bool, CodecError> {
        let Self { session, cut, .. } = self;
        let Some(session) = session.as_ref() else {
            return Ok(false);
        };
        let failed = |e: ndk::media_error::MediaError| CodecError::Encode(e.to_string());
        let DequeuedInputBufferResult::Buffer(mut input) = session
            .codec
            .dequeue_input_buffer(INPUT_WAIT)
            .map_err(failed)?
        else {
            return Ok(false);
        };
        let target = input.buffer_mut();
        target.fill(std::mem::MaybeUninit::new(0));
        // SAFETY: every byte was written just above.
        let target = unsafe {
            std::slice::from_raw_parts_mut(target.as_mut_ptr().cast::<u8>(), target.len())
        };
        let size = session.layout.required_len();
        let written = rgba_to_yuv_into(
            Self::cut_to(frame, &session.layout, cut),
            &session.layout,
            target,
        )
        .map_err(CodecError::ColorConversion);
        // Queued even when it could not be written: the buffer is the
        // codec's again, empty.
        session
            .codec
            .queue_input_buffer(
                input,
                0,
                if written.is_ok() { size } else { 0 },
                frame.timestamp_ms * 1000,
                0,
            )
            .map_err(failed)?;
        written?;
        self.in_flight += 1;
        Ok(true)
    }
}

/// `unit`, with the parameter sets in front unless it carries its own.
fn with_parameter_sets(sets: &[u8], unit: Vec<u8>) -> Vec<u8> {
    let has_own = annexb::nal_units(&unit)
        .iter()
        .any(|nal| annexb::nal_type(nal) == annexb::NAL_SPS);
    if has_own || sets.is_empty() {
        return unit;
    }
    [sets, &unit].concat()
}

impl VideoEncoder for MediaCodecEncoder {
    fn encode(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError> {
        if frame.format != PixelFormat::Rgba {
            return Err(CodecError::Encode("the camera's pictures are RGBA".into()));
        }
        // Out of `self` while the session is fed from it.
        let mut fitted = std::mem::take(&mut self.fitted);
        let units = fitted
            .fit(frame, self.quality.height())
            .map_err(CodecError::Encode)
            .and_then(|frame| self.encode_fitted(frame));
        self.fitted = fitted;
        units
    }

    fn force_keyframe(&mut self) {
        self.want_keyframe = true;
    }

    fn set_bitrate_scale_pct(&mut self, pct: u32) {
        self.bitrate_scale_pct = crate::clamp_bitrate_scale_pct(pct);
    }

    fn bitrate_scale_pct(&self) -> u32 {
        self.bitrate_scale_pct
    }

    /// The next picture is made that size, never larger than the camera's.
    fn set_quality(&mut self, quality: Quality) -> bool {
        self.quality = quality;
        true
    }

    fn frames_in_flight(&self) -> usize {
        self.in_flight
    }
}

impl MediaCodecEncoder {
    /// `frame`, at the size it is sent.
    fn encode_fitted(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError> {
        let source = (frame.width, frame.height);
        // The phone was turned, or the size stepped: a stream of the new
        // shape, which opens with a keyframe.
        if self.session.as_ref().is_none_or(|s| s.source != source) {
            self.session = None;
            self.in_flight = 0;
            self.bitrate = self.wanted_bitrate();
            self.session = Some(Self::open(source, self.bitrate)?);
            self.want_keyframe = false;
        }
        let bitrate = self.wanted_bitrate();
        if let Some(session) = &self.session {
            let mut asks = MediaFormat::new();
            let mut any = false;
            if bitrate != self.bitrate {
                asks.set_i32("video-bitrate", bitrate as i32);
                self.bitrate = bitrate;
                any = true;
            }
            if std::mem::take(&mut self.want_keyframe) {
                asks.set_i32("request-sync", 0);
                any = true;
            }
            if any && let Err(e) = session.codec.set_parameters(asks) {
                debug!("MediaCodec encoder: a change it did not take: {e}");
            }
        }
        let started = Instant::now();
        let fed = self.feed(frame)?;
        let units = self.collect(if fed { OUTPUT_WAIT } else { Duration::ZERO })?;
        if !fed {
            debug!("MediaCodec encoder: no room after {:?}", started.elapsed());
        }
        Ok(units)
    }
}
