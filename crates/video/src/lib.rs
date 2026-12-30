//! # Architecture
//!
//! ```text
//! ┌─────────┐     ┌─────────┐     ┌──────────────┐
//! │ Capture │ ──▶ │ Encoder │ ──▶ │ encoded bytes │ ──▶ network / file
//! └─────────┘     └─────────┘     └──────────────┘
//!
//! network ──▶ ┌──────────────┐ ──▶ ┌─────────┐ ──▶ ┌────────────┐
//!             │ JitterBuffer │     │ Decoder │     │ RGBA frame  │ ──▶ display
//!             └──────────────┘     └─────────┘     └────────────┘
//! ```
//!
//! The encoder preserves the source aspect ratio: `Quality` sets an upper
//! *bound* on resolution, and the actual encoded dimensions (carried in
//! [`EncodedFrame::width`]/[`EncodedFrame::height`]) are the source scaled
//! to fit inside that bound. A 1920×1200 monitor shared at `HD30` encodes
//! as 1152×720, not a stretched 1280×720.

pub mod buffer;
pub mod camera;
pub mod capture;
#[cfg(target_os = "windows")]
pub mod dxgi;

// The desktops' codec module is FFmpeg top to bottom, so it's swapped
// wholesale on targets without an FFmpeg build: there it names the
// system's own encoder (2.0). Both call it `PlatformEncoder`.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod codec;
#[cfg(any(target_os = "ios", target_os = "android"))]
#[path = "codec_phone.rs"]
pub mod codec;

// Android decodes and encodes with the platform's MediaCodec, iOS with
// VideoToolbox; their cameras are `camera2` and `avcapture`. `yuv` is their step to RGBA, `annexb` the
// re-framing VideoToolbox needs and `held` MediaCodec's pacing of the
// pictures it finishes, all platform-free so they are tested
// everywhere.
pub mod annexb;
#[cfg(target_os = "ios")]
pub mod avcapture;
#[cfg(target_os = "android")]
pub mod camera2;
pub mod gpu_priority;
pub mod held;
#[cfg(target_os = "android")]
pub mod mediacodec;
#[cfg(target_os = "android")]
pub mod mediacodec_encoder;
pub mod nv12;
pub mod pool;
// Drawn by the Windows capture only; compiled for the tests everywhere.
#[cfg(any(target_os = "windows", test))]
pub mod pointer;
pub mod upright;
#[cfg(target_os = "ios")]
pub mod videotoolbox;
#[cfg(target_os = "ios")]
pub mod videotoolbox_encoder;
#[cfg(target_os = "linux")]
pub mod x11;
pub mod yuv;

/// Quality preset for screen sharing.
///
/// Each variant encodes a resolution *bound*, frame rate, and target
/// bitrate tuned for screen content (sharp text, flat gradients,
/// occasional motion). The encoder scales the source to fit inside
/// `width() × height()` while preserving aspect ratio, and never
/// upscales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    /// ≤1280×720 @ 30 FPS — lowest bandwidth, good for slow connections.
    HD30,
    /// ≤1280×720 @ 60 FPS — smooth scrolling at modest bandwidth.
    HD60,
    /// ≤1920×1080 @ 30 FPS — sharp text, moderate motion.
    FHD30,
    /// ≤1920×1080 @ 60 FPS — best quality, needs hardware encoder.
    FHD60,
    /// ≤2560×1440 @ 30 FPS — near-native for 2K monitors, ~10 Mbps.
    ///
    /// Note: the transport's ~275 KB per-frame limit means keyframes get
    /// fewer bits per pixel than at 1080p, so the first frame after each
    /// IDR is slightly softer until P-frames sharpen it. Prefer FHD
    /// unless viewers genuinely need to read fine detail at 1:1.
    QHD30,
    /// Camera sizes (1.5), [`Quality::CAMERA`]: not share presets, not
    /// in [`Quality::ALL`]. Settings → Camera offers 1080p, 720p (the
    /// default) and 480p, and 240p for a camera that has no more; the
    /// sender steps down under its viewers' loss, never below 480p.
    Cam1080,
    Cam720,
    Cam480,
    Cam240,
}
impl std::fmt::Display for Quality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl Quality {
    /// The preset's name as the log and the telemetry write it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::HD30 => "720p 30fps",
            Self::HD60 => "720p 60fps",
            Self::FHD30 => "1080p 30fps",
            Self::FHD60 => "1080p 60fps",
            Self::QHD30 => "1440p 30fps",
            Self::Cam1080 => "1080p",
            Self::Cam720 => "720p",
            Self::Cam480 => "480p",
            Self::Cam240 => "240p",
        }
    }

    /// Maximum encoded width. The actual encoded width may be smaller
    /// to preserve the source aspect ratio.
    #[must_use]
    pub const fn width(self) -> u32 {
        match self {
            Self::HD30 | Self::HD60 | Self::Cam720 => 1280,
            Self::FHD30 | Self::FHD60 | Self::Cam1080 => 1920,
            Self::QHD30 => 2560,
            Self::Cam480 => 854,
            Self::Cam240 => 426,
        }
    }

    /// Maximum encoded height. The actual encoded height may be smaller
    /// to preserve the source aspect ratio.
    #[must_use]
    pub const fn height(self) -> u32 {
        match self {
            Self::HD30 | Self::HD60 | Self::Cam720 => 720,
            Self::FHD30 | Self::FHD60 | Self::Cam1080 => 1080,
            Self::QHD30 => 1440,
            Self::Cam480 => 480,
            Self::Cam240 => 240,
        }
    }

    #[must_use]
    pub const fn fps(self) -> u32 {
        match self {
            Self::HD30
            | Self::FHD30
            | Self::QHD30
            | Self::Cam1080
            | Self::Cam720
            | Self::Cam480
            | Self::Cam240 => 30,
            Self::HD60 | Self::FHD60 => 60,
        }
    }

    /// Target bitrate in bits/sec at 100% scale.
    ///
    /// Tuned for **screen content** (sharp text, hard edges, flat colors).
    /// Screen content needs ~1.5–2× more bitrate than camera video at the
    /// same resolution because DCT-based codecs spend more bits preserving
    /// high-frequency detail (glyphs, 1px borders, UI elements).
    ///
    /// This is the *actual* encoder target (ABR + VBV), not a hint. The
    /// sender may run below it under uplink pressure — see
    /// [`Quality::scaled_bitrate`] and [`VideoEncoder::set_bitrate_scale_pct`].
    ///
    /// 1080p was raised a quarter on 2026-10-17 (8 → 10 Mbit/s at 60 fps,
    /// 6 → 7.5 at 30): the frames between keyframes, ~59 of 60, are what
    /// the target buys, and at 8 they softened on motion and scrolling.
    #[must_use]
    pub const fn bitrate(self) -> u32 {
        match self {
            Self::HD30 => 3_500_000,
            Self::HD60 => 4_500_000,
            Self::FHD30 => 7_500_000,
            // 1440p at 30 has about the pixel rate of 1080p at 60.
            Self::FHD60 | Self::QHD30 => 10_000_000,
            // Camera content: soft edges, little to keep sharp — about
            // half what a screen needs at the same size.
            Self::Cam1080 => 3_000_000,
            Self::Cam720 => 1_700_000,
            Self::Cam480 => 850_000,
            Self::Cam240 => 350_000,
        }
    }

    /// [`Quality::bitrate`] scaled to `pct` percent, with `pct` clamped to
    /// [`MIN_BITRATE_SCALE_PCT`]`..=100`. Resolution and frame rate are
    /// unaffected — a scaled session encodes the same frames with fewer
    /// bits each.
    // `From` isn't const, so the widening is an `as`; the result is ≤
    // bitrate() and can't truncate.
    #[must_use]
    pub const fn scaled_bitrate(self, pct: u32) -> u32 {
        let pct = clamp_bitrate_scale_pct(pct);
        // u64 intermediate: 10 Mbit × 100 overflows u32.
        (self.bitrate() as u64 * pct as u64 / 100) as u32
    }

    /// Duration of one frame.
    #[must_use]
    pub const fn frame_duration(self) -> std::time::Duration {
        std::time::Duration::from_nanos(1_000_000_000 / self.fps() as u64)
    }

    pub const ALL: &'static [Quality] = &[
        Self::HD30,
        Self::HD60,
        Self::FHD30,
        Self::FHD60,
        Self::QHD30,
    ];

    /// Stable string key for persisting a preset in settings files.
    ///
    /// Unlike an index into [`Quality::ALL`], these survive reordering
    /// or insertion of new presets in future versions.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::HD30 => "hd30",
            Self::HD60 => "hd60",
            Self::FHD30 => "fhd30",
            Self::FHD60 => "fhd60",
            Self::QHD30 => "qhd30",
            Self::Cam1080 => "cam1080",
            Self::Cam720 => "cam720",
            Self::Cam480 => "cam480",
            Self::Cam240 => "cam240",
        }
    }

    /// Inverse of [`Quality::key`]. Returns `None` for unknown keys
    /// (e.g. a settings file written by a newer version).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .chain(Self::CAMERA)
            .copied()
            .find(|q| q.key() == key)
    }

    /// The camera sizes, largest first.
    pub const CAMERA: &'static [Quality] =
        &[Self::Cam1080, Self::Cam720, Self::Cam480, Self::Cam240];

    /// The default camera size.
    pub const CAMERA_DEFAULT: Quality = Self::Cam720;

    /// The size a camera steps down to under loss, at the least: the
    /// picture stays sharp on a high-density screen.
    pub const CAMERA_FLOOR: Quality = Self::Cam480;

    /// The largest camera size no taller than `height` (240p below it).
    #[must_use]
    pub fn camera_for_height(height: u32) -> Self {
        Self::CAMERA
            .iter()
            .copied()
            .find(|q| q.height() <= height)
            .unwrap_or(Self::Cam240)
    }

    /// What Settings → Camera offers for a camera whose tallest picture
    /// is `max_height` (`None`: not known): 1080p, 720p and 480p as far
    /// as the camera goes, and its own size when that is below 480p.
    #[must_use]
    pub fn camera_choices(max_height: Option<u32>) -> Vec<Self> {
        let Some(max) = max_height else {
            return vec![Self::Cam1080, Self::Cam720, Self::Cam480];
        };
        let mut out: Vec<Self> = Self::CAMERA
            .iter()
            .copied()
            .filter(|q| q.height() <= max && q.height() >= Self::CAMERA_FLOOR.height())
            .collect();
        if out.is_empty() {
            out.push(Self::camera_for_height(max));
        }
        out
    }
}

/// Which encoder a share opens (Settings → Stream, 1.4.0). Hardware
/// means the GPU's (NVENC, Quick Sync, AMF, `VideoToolbox`), software
/// means libx264 on the CPU; the names are `codec::ENCODER_PRIORITY`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EncoderPreference {
    /// A hardware encoder when one opens, libx264 otherwise — what
    /// every share did before 1.4.0.
    #[default]
    Auto,
    /// A hardware encoder or nothing: the share does not start without
    /// one, and says so, instead of quietly costing the CPU.
    Hardware,
    /// libx264 whatever the GPU offers: the way around a driver whose
    /// encoder opens but streams badly.
    Software,
}

impl EncoderPreference {
    pub const ALL: &'static [Self] = &[Self::Auto, Self::Hardware, Self::Software];

    /// Stable key for the settings file (`share.encoder`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Hardware => "gpu",
            Self::Software => "cpu",
        }
    }

    /// Inverse of [`Self::key`]; `None` for a key this version does
    /// not know.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.key() == key)
    }

    /// Whether an encoder of this `FFmpeg` name may be opened under
    /// this preference.
    #[must_use]
    pub fn allows(self, encoder_name: &str) -> bool {
        let software = encoder_name == SOFTWARE_ENCODER;
        match self {
            Self::Auto => true,
            Self::Hardware => !software,
            Self::Software => software,
        }
    }
}

/// The one software encoder in the `FFmpeg` builds baucord ships with.
pub const SOFTWARE_ENCODER: &str = "libx264";

/// Lowest bitrate scale an encoder accepts, in percent of the preset. A
/// mechanism bound, not policy: the sender's ladder decides how far down
/// it actually goes (and applies its own absolute floor); this only keeps
/// a stray value from opening a session at a bitrate rate control can't
/// work with.
pub const MIN_BITRATE_SCALE_PCT: u32 = 10;

/// Clamp a bitrate scale into the range the encoder honors.
#[must_use]
pub const fn clamp_bitrate_scale_pct(pct: u32) -> u32 {
    if pct < MIN_BITRATE_SCALE_PCT {
        MIN_BITRATE_SCALE_PCT
    } else if pct > 100 {
        100
    } else {
        pct
    }
}

// ---------------------------------------------------------------------------
// Frame types
// ---------------------------------------------------------------------------

/// Byte layout of a [`Frame`]'s pixel data.
///
/// The DXGI streaming backend delivers **BGRA** exactly as the desktop
/// stores it; converting to RGBA on the CPU would be a wasted full-frame
/// pass, since swscale accepts BGRA input directly. The screenshot
/// backend (and everything else) stays RGBA. A phone's camera gives what
/// its encoder takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// Four bytes a pixel, as the next.
    Rgba,
    Bgra,
    /// See [`nv12`].
    Nv12,
}

/// A raw captured frame ready for encoding (see [`PixelFormat`] for the
/// byte layout).
///
/// Not `Clone` by design — pixel buffers are large (3.7 MB at 1080p).
/// Pass by reference or transfer ownership explicitly.
pub struct Frame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Capture timestamp in milliseconds (monotonic, capturer-relative).
    /// Used as the encoder PTS, so it also drives keyframe cadence and
    /// rate control under variable capture rates.
    pub timestamp_ms: u64,
    pub format: PixelFormat,
}

/// Encoded H.264 data for one frame (one access unit).
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub timestamp_ms: u64,
    pub is_keyframe: bool,
    /// Actual encoded width (aspect-preserving fit inside the Quality bound).
    pub width: u32,
    /// Actual encoded height (aspect-preserving fit inside the Quality bound).
    pub height: u32,
}

/// How a [`DecodedFrame`]'s bytes are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureFormat {
    /// Tightly packed RGBA, `width × height × 4` bytes.
    Rgba,
    /// Tightly packed BGRA, the same size (iOS's `VideoToolbox`).
    /// Whoever shows the picture swaps it into RGBA as it writes the
    /// buffer it draws from ([`yuv::bgra_to_rgba_into`]): the decoder
    /// used to zero-fill a buffer and swap into it, and the picture was
    /// then copied once more.
    Bgra,
    /// The decoder's own 4:2:0 planes (Android's `MediaCodec`). Whoever
    /// shows the picture converts it ([`yuv::to_rgba_into`]) straight
    /// into the buffer it draws from, and only the pictures it will
    /// actually draw: converting every decoded frame, one core at a
    /// time, was most of a mid-range phone's time per frame (MOB-18).
    Yuv420 {
        layout: yuv::Yuv420Layout,
        color: yuv::ColorSpec,
    },
}

/// A decoded frame ready for display: RGBA, or YUV planes to convert
/// (see [`PictureFormat`]). Give `data` back to [`pool::recycle`] once
/// done with it.
///
/// Not `Clone` by design — same reasoning as [`Frame`].
pub struct DecodedFrame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: PictureFormat,
}

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

/// Errors from screen capture operations.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("failed to enumerate monitors: {0}")]
    MonitorList(String),
    #[error("monitor index {0} not found")]
    MonitorNotFound(usize),
    #[error("capture failed: {0}")]
    Capture(String),
}

/// Errors from encode/decode operations.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("encoder init failed: {0}")]
    EncoderInit(String),
    #[error("decoder init failed: {0}")]
    DecoderInit(String),
    #[error("encode failed: {0}")]
    Encode(String),
    #[error("decode failed: {0}")]
    Decode(String),
    /// See [`check_decoded_size`].
    #[error("{width}x{height} picture refused, the limit is {MAX_DECODED_SIDE} a side")]
    TooLarge { width: u32, height: u32 },
    #[error("color conversion failed: {0}")]
    ColorConversion(String),
    #[error("no usable H.264 encoder (tried: {0})")]
    NoEncoder(String),
}

/// The largest side of a picture a decoder hands out: the bound the wire
/// puts on the size a frame announces (`protocol::MAX_VIDEO_DIMENSION`).
/// The picture's real size comes from the bitstream, which the sharer
/// writes: with no bound of its own, a few hundred bytes claiming
/// 16000×16000 cost every viewer over a gigabyte.
pub const MAX_DECODED_SIDE: u32 = 4096;

/// Refuse a picture larger than [`MAX_DECODED_SIDE`] on either side.
/// Every decoder asks before it allocates anything of that size.
///
/// # Errors
/// [`CodecError::TooLarge`].
pub fn check_decoded_size(width: u32, height: u32) -> Result<(), CodecError> {
    if width > MAX_DECODED_SIDE || height > MAX_DECODED_SIDE {
        return Err(CodecError::TooLarge { width, height });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Codec traits — allows swapping backends generically
// ---------------------------------------------------------------------------

/// Human-readable list of H.264 NAL unit types in an Annex-B access
/// unit, e.g. `"SPS,PPS,IDR"` — a diagnostic aid for verifying what an
/// encoder actually emitted. Hardware encoder wrappers have quirks
/// (missing in-band parameter sets, I-slices flagged as keyframes),
/// and this makes them visible from the sender's log alone.
#[must_use]
pub fn describe_annexb_nals(data: &[u8]) -> String {
    let names: Vec<String> = annexb::nal_units(data)
        .into_iter()
        .map(|unit| match annexb::nal_type(unit) {
            1 => "slice".to_string(),
            5 => "IDR".to_string(),
            6 => "SEI".to_string(),
            7 => "SPS".to_string(),
            8 => "PPS".to_string(),
            9 => "AUD".to_string(),
            t => format!("nal{t}"),
        })
        .collect();
    if names.is_empty() {
        "no start codes found".to_string()
    } else {
        names.join(",")
    }
}

/// Encoder that converts RGBA frames into an H.264 bitstream.
pub trait VideoEncoder {
    /// Encode one RGBA frame.
    ///
    /// Returns **zero or more** encoded access units:
    ///
    /// - Zero while a hardware encoder is still filling its pipeline
    ///   (the first few calls on NVENC/QSV/AMF may produce no output).
    /// - More than one when a delayed encoder flushes multiple pending
    ///   access units at once.
    ///
    /// Each returned [`EncodedFrame`] is exactly one access unit with its
    /// own timestamp and keyframe flag — send each one as its own network
    /// frame with its own sequence number. Never concatenate them.
    fn encode(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError>;

    /// Encode `frame` again: the picture [`VideoEncoder::encode`] last
    /// took, with only its timestamp moved on — a still screen's
    /// once-a-second refresh. The same output contract. A backend
    /// should leave the still time out of its keyframe cadence: an
    /// unchanged picture needs no new keyframe until somebody asks
    /// ([`VideoEncoder::force_keyframe`]).
    ///
    /// # Errors
    /// As [`VideoEncoder::encode`].
    fn encode_repeat(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError> {
        self.encode(frame)
    }

    /// Run rate control at `pct` percent of the preset bitrate (clamped
    /// to [`MIN_BITRATE_SCALE_PCT`]`..=100`). Resolution and frame rate
    /// stay as the preset says; only bits per frame change.
    ///
    /// Takes effect on the next [`VideoEncoder::encode`] call. The
    /// `FFmpeg` backend reopens its session for this, so the first frame
    /// at the new rate is an IDR with parameter sets — a recovery point
    /// for viewers who lost packets on the way down. Frames in flight
    /// inside a hardware encoder's pipeline are discarded without
    /// consuming sequence numbers.
    ///
    /// Backends that cannot change rate treat this as a no-op and keep
    /// reporting 100 from [`VideoEncoder::bitrate_scale_pct`].
    fn set_bitrate_scale_pct(&mut self, _pct: u32) {}

    /// Encode at `quality` from the next frame on, keeping the encoder
    /// that was found: its next session opens at the new size and rate,
    /// with an IDR. `false` from a backend that cannot, whose caller
    /// makes a new encoder instead (which probes every encoder again).
    fn set_quality(&mut self, _quality: Quality) -> bool {
        false
    }

    /// The scale currently requested via
    /// [`VideoEncoder::set_bitrate_scale_pct`], in percent.
    fn bitrate_scale_pct(&self) -> u32 {
        100
    }

    /// Force the next encoded frame to be a keyframe (IDR).
    ///
    /// Used when a new viewer subscribes or a viewer reports an
    /// unrecoverable gap — they need an IDR with SPS/PPS parameter sets
    /// before they can decode any P-frames.
    fn force_keyframe(&mut self);

    /// Whether a forced keyframe is queued but not yet encoded.
    ///
    /// With change-driven capture backends, no frames flow while the
    /// screen is static — the capture loop uses this to know it must
    /// re-encode the held frame *now* (a viewer is waiting on an IDR)
    /// instead of waiting for the next refresh tick.
    fn keyframe_pending(&self) -> bool {
        false
    }

    /// Whether [`VideoEncoder::force_keyframe`] can actually produce an
    /// IDR on demand.
    ///
    /// `FFmpeg`'s AMF wrapper (through 7.1) ignores frame-level keyframe
    /// requests — IDRs only appear when the encoder's own period
    /// elapses, counted in *submitted frames*. When this is `false`,
    /// the capture loop must keep frames flowing (even on a static
    /// screen) after a keyframe request so that period actually passes.
    fn supports_forced_keyframes(&self) -> bool {
        true
    }

    /// The last frame came out `bytes` long, over `limit`
    /// (`protocol::MAX_VIDEO_FRAME_BYTES`), and was dropped: raise the
    /// minimum quantizer the next session opens with — as far as that
    /// frame needed — so the keyframe that replaces it is smaller. It
    /// binds every frame of the session, not only keyframes. Returns the
    /// new floor, or `None` when the backend has none or the highest is
    /// already in force. The floor eases on its own once keyframes come
    /// out with room under the limit.
    fn frame_too_large(&mut self, _bytes: usize, _limit: usize) -> Option<u32> {
        None
    }

    /// The minimum quantizer [`Self::frame_too_large`] put in force.
    fn qp_floor(&self) -> Option<u32> {
        None
    }

    /// Frames submitted whose access units have not come out yet.
    fn frames_in_flight(&self) -> usize {
        0
    }

    /// The access units that finished since the last call, without
    /// submitting a frame. Capture is change-driven, so a still screen
    /// makes no `encode` calls; this is how the frames a hardware
    /// encoder still holds leave on the next tick instead of with the
    /// next change or refresh.
    ///
    /// # Errors
    /// As [`Self::encode`].
    fn drain(&mut self) -> Result<Vec<EncodedFrame>, CodecError> {
        Ok(Vec::new())
    }

    /// Whether finished output leaves only with a later submission, so
    /// that [`Self::drain`] cannot bring out the last frame's access
    /// unit: the caller then submits the held frame once more after a
    /// change (`FFmpeg` 7.1's AMF wrapper).
    fn output_needs_input(&self) -> bool {
        false
    }
}

/// Where one [`VideoDecoder::decode`] call that produced a picture
/// spent its time, for the viewer's log: the codec (handing it the
/// frame and waiting for a picture — on Android and macOS/iOS the
/// hardware) against getting the picture out of it (`output` — desktop:
/// the colour conversion to RGBA; Android: copying the YUV planes out,
/// the conversion happening later and only for pictures that will be
/// shown, see [`PictureFormat::Yuv420`]). A device that cannot keep up
/// is fixed in different places depending on which one is slow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodeTiming {
    pub codec: std::time::Duration,
    pub output: std::time::Duration,
}

/// Decoder that turns an H.264 bitstream back into pictures (RGBA, or
/// YUV planes to convert — see [`PictureFormat`]).
pub trait VideoDecoder {
    /// Returns `Ok(None)` when the decoder is still buffering (needs more NALs).
    fn decode(&mut self, encoded: &EncodedFrame) -> Result<Option<DecodedFrame>, CodecError>;

    /// Flush decoder state, clearing internal reference frame buffers.
    ///
    /// Call before decoding a keyframe that follows a known gap so stale
    /// reference state can't leak into the new GOP. (Resolution changes
    /// are handled automatically; flushing for those is not required.)
    fn flush(&mut self) {}

    /// Hand out pictures whose short side is `lines` at most (aspect
    /// kept, never upscaled), for a picture drawn small: one camera of
    /// many, on a square tile. The short side, as that is what fills the
    /// square, and an upright phone's is its width. The `MediaCodec` backend hands
    /// out the decoder's own planes, to be read at half size when they
    /// are twice the bound ([`yuv::Yuv420Layout::halved_for`]);
    /// `VideoToolbox` ignores it.
    fn set_output_lines(&mut self, _lines: u32) {}

    /// The split of the last `decode` call that returned a picture
    /// (see [`DecodeTiming`]); `None` from backends that do both in
    /// one step.
    fn last_timing(&self) -> Option<DecodeTiming> {
        None
    }

    /// A picture finished (or held back) since the last `decode`, handed
    /// out once frames have stopped coming for a while — the sharer's
    /// screen went still — so the last picture before a pause does not
    /// wait for the next frame. The caller asks between frames, as often
    /// as it likes; `Ok(None)` from backends whose `decode` hands out
    /// every picture itself.
    ///
    /// # Errors
    /// As [`Self::decode`].
    fn poll(&mut self) -> Result<Option<DecodedFrame>, CodecError> {
        Ok(None)
    }

    /// When a [`Self::poll`] could next hand out a picture, at `now`:
    /// `None` when none can come without another frame (the default —
    /// `decode` hands out every picture itself). The caller sleeps until
    /// then instead of asking on a short timer.
    fn next_poll(&self, _now: std::time::Instant) -> Option<std::time::Instant> {
        None
    }

    /// The decoder lost its session (a failed decode; iOS takes it back
    /// in the background) and drops every frame until a keyframe: the
    /// caller asks the sharer for one. A still share sends none of its
    /// own, and the picture stayed frozen.
    fn needs_keyframe(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nal_types_are_named_in_order() {
        let au = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3, 0, 0, 1, 0x0C, 4,
        ];
        assert_eq!(describe_annexb_nals(&au), "SPS,PPS,IDR,nal12");
        assert_eq!(describe_annexb_nals(&[1, 2, 3]), "no start codes found");
    }

    #[test]
    fn a_picture_is_refused_past_the_limit_on_either_side() {
        for (w, h) in [(16, 16), (4096, 2160), (2160, 4096), (4096, 4096)] {
            assert!(check_decoded_size(w, h).is_ok(), "{w}x{h}");
        }
        for (w, h) in [(4097, 16), (16, 4097), (16_000, 16_000), (u32::MAX, 1)] {
            assert!(
                matches!(check_decoded_size(w, h), Err(CodecError::TooLarge { .. })),
                "{w}x{h}"
            );
        }
    }

    mod encoder_preference {
        use super::*;

        #[test]
        fn keys_round_trip() {
            for pref in EncoderPreference::ALL {
                assert_eq!(EncoderPreference::from_key(pref.key()), Some(*pref));
            }
            assert_eq!(EncoderPreference::from_key("vulkan"), None);
            assert_eq!(EncoderPreference::default(), EncoderPreference::Auto);
        }

        #[test]
        fn hardware_and_software_split_the_list() {
            assert!(EncoderPreference::Auto.allows("h264_nvenc"));
            assert!(EncoderPreference::Auto.allows(SOFTWARE_ENCODER));
            assert!(EncoderPreference::Hardware.allows("h264_nvenc"));
            assert!(!EncoderPreference::Hardware.allows(SOFTWARE_ENCODER));
            assert!(!EncoderPreference::Software.allows("h264_videotoolbox"));
            assert!(EncoderPreference::Software.allows(SOFTWARE_ENCODER));
        }
    }

    mod scaled_bitrate {
        use super::*;

        #[test]
        fn returns_preset_bitrate_at_100() {
            assert_eq!(Quality::FHD60.scaled_bitrate(100), 10_000_000);
        }

        #[test]
        fn scales_linearly() {
            assert_eq!(Quality::FHD60.scaled_bitrate(50), 5_000_000);
        }

        #[test]
        fn rounds_down_on_inexact_percent() {
            assert_eq!(Quality::HD30.scaled_bitrate(35), 1_225_000);
        }

        #[test]
        fn clamps_below_minimum_to_minimum() {
            assert_eq!(
                Quality::QHD30.scaled_bitrate(0),
                Quality::QHD30.scaled_bitrate(MIN_BITRATE_SCALE_PCT)
            );
        }

        #[test]
        fn clamps_above_100_to_preset() {
            assert_eq!(Quality::QHD30.scaled_bitrate(250), Quality::QHD30.bitrate());
        }
    }

    mod clamp_bitrate_scale_pct {
        use super::*;

        #[test]
        fn passes_values_inside_range() {
            assert_eq!(clamp_bitrate_scale_pct(70), 70);
        }

        #[test]
        fn raises_zero_to_minimum() {
            assert_eq!(clamp_bitrate_scale_pct(0), MIN_BITRATE_SCALE_PCT);
        }

        #[test]
        fn lowers_overshoot_to_100() {
            assert_eq!(clamp_bitrate_scale_pct(u32::MAX), 100);
        }
    }
}

#[cfg(test)]
mod camera_quality_tests {
    use super::Quality;

    #[test]
    fn the_choices_follow_the_camera() {
        assert_eq!(
            Quality::camera_choices(None),
            vec![Quality::Cam1080, Quality::Cam720, Quality::Cam480]
        );
        assert_eq!(
            Quality::camera_choices(Some(720)),
            vec![Quality::Cam720, Quality::Cam480]
        );
        assert_eq!(Quality::camera_choices(Some(1440)).len(), 3);
        // A 240p camera: its own size, though it is under the floor.
        assert_eq!(Quality::camera_choices(Some(240)), vec![Quality::Cam240]);
        assert_eq!(Quality::camera_choices(Some(360)), vec![Quality::Cam240]);
    }

    #[test]
    fn camera_keys_round_trip_and_a_size_finds_its_rung() {
        for q in Quality::CAMERA {
            assert_eq!(Quality::from_key(q.key()), Some(*q));
        }
        assert_eq!(Quality::camera_for_height(800), Quality::Cam720);
        assert_eq!(Quality::camera_for_height(100), Quality::Cam240);
    }
}
