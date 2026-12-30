//! The phones' encoder, under the name the desktops' `FFmpeg` one goes
//! by: `MediaCodec` on Android, `VideoToolbox` on iOS. It encodes the
//! phone's own camera; a phone does not share its screen. The decoders
//! are in `mediacodec.rs` and `videotoolbox.rs` (the client's
//! `create_decoder` picks them).

/// This system's H.264 encoder, by the name every platform has for it.
#[cfg(target_os = "android")]
pub type PlatformEncoder = crate::mediacodec_encoder::MediaCodecEncoder;
/// This system's H.264 encoder, by the name every platform has for it.
#[cfg(target_os = "ios")]
pub type PlatformEncoder = crate::videotoolbox_encoder::VideoToolboxEncoder;
