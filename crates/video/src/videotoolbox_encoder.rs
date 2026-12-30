//! iOS's H.264 encoder: a `VTCompressionSession`, for the phone's own
//! camera. `mediacodec_encoder.rs` is the sibling.
//!
//! The camera's BGRA picture is lent to the session without a copy and
//! encoded synchronously: `complete_frames` returns once the callback
//! has run, so nothing refers to the picture, or to this stack, after
//! [`VideoEncoder::encode`] does. The session writes length-prefixed
//! units; [`annexb::from_avcc`] makes them what the wire carries, with
//! the parameter sets in front of every keyframe.
//!
//! iOS takes the hardware encoder away from an app in the background.
//! The camera is closed by then; a session lost all the same is made
//! again at the next picture.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use log::{info, warn};
use objc2_core_foundation::{
    kCFBooleanFalse, kCFBooleanTrue, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString,
    CFType,
};
use objc2_core_media::{
    kCMFormatDescriptionColorPrimaries_ITU_R_709_2,
    kCMFormatDescriptionTransferFunction_ITU_R_709_2, kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2,
    kCMTimeInvalid, kCMVideoCodecType_H264, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
};
use objc2_core_video::{kCVPixelFormatType_32BGRA, CVPixelBuffer, CVPixelBufferCreateWithBytes};
use objc2_video_toolbox::{
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ColorPrimaries, kVTCompressionPropertyKey_ExpectedFrameRate,
    kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, kVTCompressionPropertyKey_ProfileLevel,
    kVTCompressionPropertyKey_RealTime, kVTCompressionPropertyKey_TransferFunction,
    kVTCompressionPropertyKey_YCbCrMatrix, kVTEncodeFrameOptionKey_ForceKeyFrame,
    kVTProfileLevel_H264_Main_AutoLevel, VTCompressionSession, VTEncodeInfoFlags,
    VTSessionSetProperty,
};

use crate::upright::{Fit, PHONE_FPS};
use crate::{
    annexb, CodecError, EncodedFrame, EncoderPreference, Frame, PixelFormat, Quality, VideoEncoder,
};

/// Seconds between keyframes nobody asked for. A viewer who needs one
/// asks.
const KEYFRAME_EVERY_S: i32 = 10;

struct Session {
    vt: CFRetained<VTCompressionSession>,
    size: (u32, u32),
    bitrate: u32,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: a valid session we own; no picture is being encoded
        // (`encode` waits for each).
        unsafe { self.vt.invalidate() };
    }
}

impl Session {
    fn set(&self, key: &CFString, value: &CFType, what: &str) {
        // SAFETY: a valid session, a constant key and a value of the
        // type the key documents; both are retained by the session.
        let status = unsafe { VTSessionSetProperty(&self.vt, key, Some(value)) };
        if status != 0 {
            warn!("VideoToolbox encoder: {what} not taken (OSStatus {status})");
        }
    }

    fn set_bitrate(&mut self, bitrate: u32) {
        self.bitrate = bitrate;
        // SAFETY: an immutable CFString constant of VideoToolbox.
        let key = unsafe { kVTCompressionPropertyKey_AverageBitRate };
        self.set(key, &CFNumber::new_i32(bitrate as i32), "bitrate");
    }
}

/// What the callback leaves: one access unit, or why there is none.
type Output = Option<Result<(Vec<u8>, bool), String>>;

/// How many sessions may be lost in a row before the encoder gives up.
const SESSIONS_LOST: u32 = 5;

pub struct VideoToolboxEncoder {
    quality: Quality,
    bitrate_scale_pct: u32,
    session: Option<Session>,
    want_keyframe: bool,
    /// Sessions lost one after the other, with no picture between.
    lost: u32,
    fitted: Fit,
}

// SAFETY: `VTCompressionSession` may be used from any thread, one at a
// time; the encoder is owned by the camera thread.
unsafe impl Send for VideoToolboxEncoder {}

impl VideoToolboxEncoder {
    /// # Errors
    /// Never here: the session is made at the first picture, whose size
    /// it needs.
    pub fn new_with(
        quality: Quality,
        _preference: EncoderPreference,
        _skip: &[&str],
    ) -> Result<Self, CodecError> {
        Ok(Self {
            quality,
            bitrate_scale_pct: 100,
            session: None,
            want_keyframe: false,
            lost: 0,
            fitted: Fit::default(),
        })
    }

    /// For the log and the telemetry, as `FFmpeg` names its own.
    #[must_use]
    pub fn encoder_name(&self) -> &'static str {
        "h264_videotoolbox"
    }

    fn open(size: (u32, u32), bitrate: u32) -> Result<Session, CodecError> {
        let mut raw: *mut VTCompressionSession = ptr::null_mut();
        // SAFETY: the callback is a function with the documented
        // signature and reads only what each `encode_frame` hands it;
        // `raw` receives a +1 reference on success.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                size.0 as i32,
                size.1 as i32,
                kCMVideoCodecType_H264,
                None,
                None,
                None,
                Some(on_encoded),
                ptr::null_mut(),
                NonNull::from(&mut raw),
            )
        };
        let vt = NonNull::new(raw).filter(|_| status == 0).ok_or_else(|| {
            CodecError::EncoderInit(format!("VTCompressionSession: OSStatus {status}"))
        })?;
        let mut session = Session {
            // SAFETY: the +1 reference `create` gave us.
            vt: unsafe { CFRetained::from_raw(vt) },
            size,
            bitrate,
        };
        // SAFETY (every constant read here): immutable constants of the
        // frameworks, there since before iOS 17.
        unsafe {
            let yes: &CFBoolean = kCFBooleanTrue.expect("a constant of CoreFoundation");
            let no: &CFBoolean = kCFBooleanFalse.expect("a constant of CoreFoundation");
            session.set(kVTCompressionPropertyKey_RealTime, yes, "real time");
            session.set(
                kVTCompressionPropertyKey_AllowFrameReordering,
                no,
                "no B-frames",
            );
            session.set(
                kVTCompressionPropertyKey_ProfileLevel,
                kVTProfileLevel_H264_Main_AutoLevel,
                "profile",
            );
            session.set(
                kVTCompressionPropertyKey_ExpectedFrameRate,
                &CFNumber::new_i32(PHONE_FPS as i32),
                "frame rate",
            );
            session.set(
                kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
                &CFNumber::new_i32(KEYFRAME_EVERY_S),
                "keyframe interval",
            );
            session.set(
                kVTCompressionPropertyKey_ColorPrimaries,
                kCMFormatDescriptionColorPrimaries_ITU_R_709_2,
                "primaries",
            );
            session.set(
                kVTCompressionPropertyKey_TransferFunction,
                kCMFormatDescriptionTransferFunction_ITU_R_709_2,
                "transfer",
            );
            session.set(
                kVTCompressionPropertyKey_YCbCrMatrix,
                kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2,
                "matrix",
            );
        }
        session.set_bitrate(bitrate);
        info!(
            "VideoToolbox: encoding {}x{} at {} kbit/s",
            size.0,
            size.1,
            bitrate / 1000
        );
        Ok(session)
    }
}

/// `frame`'s bytes as a pixel buffer that borrows them.
fn lend(frame: &Frame) -> Result<CFRetained<CVPixelBuffer>, CodecError> {
    let row = frame.width as usize * 4;
    if frame.data.len() < row * frame.height as usize || row == 0 {
        return Err(CodecError::Encode(format!(
            "{} bytes for a {}x{} picture",
            frame.data.len(),
            frame.width,
            frame.height
        )));
    }
    let mut raw: *mut CVPixelBuffer = ptr::null_mut();
    // SAFETY: the bytes are as many as the size and row length say
    // (checked above) and outlive the buffer: `encode` drops it before
    // it returns `frame` to its owner, after the session is done with
    // it. Nothing writes through the pointer. No release callback, since
    // nothing is handed over. `raw` receives a +1 reference on success.
    let status = unsafe {
        CVPixelBufferCreateWithBytes(
            None,
            frame.width as usize,
            frame.height as usize,
            kCVPixelFormatType_32BGRA,
            NonNull::from(frame.data.as_slice()).cast(),
            row,
            None,
            ptr::null_mut(),
            None,
            NonNull::from(&mut raw),
        )
    };
    match NonNull::new(raw).filter(|_| status == 0) {
        // SAFETY: the +1 reference the call gave us.
        Some(buffer) => Ok(unsafe { CFRetained::from_raw(buffer) }),
        None => Err(CodecError::Encode(format!(
            "pixel buffer: CVReturn {status}"
        ))),
    }
}

/// The session's callback: runs inside `complete_frames`.
unsafe extern "C-unwind" fn on_encoded(
    _session_context: *mut c_void,
    frame_context: *mut c_void,
    status: i32,
    flags: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    // SAFETY: `encode` passes the address of an `Output` on its stack
    // and waits for this call before it goes on.
    let Some(output) = (unsafe { frame_context.cast::<Output>().as_mut() }) else {
        return;
    };
    if status != 0 {
        *output = Some(Err(format!("OSStatus {status}")));
        return;
    }
    // SAFETY: null, or a sample buffer valid for the call.
    let Some(sample) = (unsafe { sample.as_ref() }) else {
        if !flags.contains(VTEncodeInfoFlags::FrameDropped) {
            *output = Some(Err("no sample".into()));
        }
        return;
    };
    *output = Some(access_unit(sample));
}

/// One finished sample as the wire's access unit.
fn access_unit(sample: &CMSampleBuffer) -> Result<(Vec<u8>, bool), String> {
    // SAFETY: a valid sample buffer; the getters return +0 references
    // the binding retains.
    let (block, format) = unsafe { (sample.data_buffer(), sample.format_description()) };
    let block = block.ok_or("no data in the sample")?;
    // SAFETY: a valid block buffer.
    let len = unsafe { block.data_length() };
    let mut avcc = vec![0u8; len];
    if let Some(first) = NonNull::new(avcc.as_mut_ptr()) {
        // SAFETY: `avcc` holds the `len` bytes asked for.
        let status = unsafe { block.copy_data_bytes(0, len, first.cast()) };
        if status != 0 {
            return Err(format!("copying the sample: OSStatus {status}"));
        }
    }
    let sets = format.map(|f| parameter_sets(&f)).unwrap_or_default();
    annexb::from_avcc(&avcc, &sets)
}

/// The SPS and PPS a format description carries.
fn parameter_sets(format: &CMFormatDescription) -> Vec<Vec<u8>> {
    let mut sets = Vec::new();
    let mut count = 1;
    while sets.len() < count {
        let (mut bytes, mut len) = (ptr::null(), 0);
        // SAFETY: a valid description; the out pointers are ours.
        let status = unsafe {
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format,
                sets.len(),
                &raw mut bytes,
                &raw mut len,
                &raw mut count,
                ptr::null_mut(),
            )
        };
        if status != 0 || bytes.is_null() {
            break;
        }
        // SAFETY: `len` bytes the description owns, copied while it is
        // borrowed.
        sets.push(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
    }
    sets
}

impl VideoEncoder for VideoToolboxEncoder {
    fn encode(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError> {
        if frame.format != PixelFormat::Bgra {
            return Err(CodecError::Encode("the camera's pictures are BGRA".into()));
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
}

impl VideoToolboxEncoder {
    /// `frame`, at the size it is sent.
    fn encode_fitted(&mut self, frame: &Frame) -> Result<Vec<EncodedFrame>, CodecError> {
        let size = (frame.width, frame.height);
        let bitrate = self.quality.scaled_bitrate(self.bitrate_scale_pct);
        // The phone was turned, or the size stepped: a stream of the new
        // shape.
        let session = match self.session.take() {
            Some(mut session) if session.size == size => {
                if session.bitrate != bitrate {
                    session.set_bitrate(bitrate);
                }
                session
            }
            old => {
                drop(old);
                Self::open(size, bitrate)?
            }
        };
        let options = std::mem::take(&mut self.want_keyframe).then(|| {
            // SAFETY: immutable constants of the frameworks.
            let (key, yes) = unsafe {
                (
                    kVTEncodeFrameOptionKey_ForceKeyFrame,
                    kCFBooleanTrue.expect("a constant of CoreFoundation"),
                )
            };
            CFDictionary::<CFString, CFBoolean>::from_slices(&[key], &[yes])
        });
        let picture = lend(frame)?;
        let mut output: Output = None;
        // SAFETY: the picture and `output` outlive the call that uses
        // them: `complete_frames` below returns once the callback for
        // every picture given has run. It runs whatever `encode_frame`
        // answered, so an error leaves nothing pending either.
        let (given, finished) = unsafe {
            let given = session.vt.encode_frame(
                &picture,
                CMTime::new(i64::try_from(frame.timestamp_ms).unwrap_or(0), 1000),
                kCMTimeInvalid,
                options.as_ref().map(|o| (**o).as_ref()),
                (&raw mut output).cast(),
                ptr::null_mut(),
            );
            (given, session.vt.complete_frames(kCMTimeInvalid))
        };
        drop(picture);
        if given != 0 || finished != 0 {
            // Lost, as after the background: made again at the next
            // picture, which then is a keyframe. An error here turns the
            // camera off, so it takes a few in a row.
            self.lost += 1;
            let why = format!("VTCompressionSession: OSStatus {given}, {finished}");
            if self.lost > SESSIONS_LOST {
                return Err(CodecError::Encode(why));
            }
            log::warn!("{why}; starting another");
            return Ok(Vec::new());
        }
        self.lost = 0;
        self.session = Some(session);
        match output {
            // Dropped by the encoder to keep its rate.
            None => Ok(Vec::new()),
            Some(Err(e)) => Err(CodecError::Encode(e)),
            Some(Ok((data, is_keyframe))) => Ok(vec![EncodedFrame {
                data,
                timestamp_ms: frame.timestamp_ms,
                is_keyframe,
                width: size.0,
                height: size.1,
            }]),
        }
    }
}
