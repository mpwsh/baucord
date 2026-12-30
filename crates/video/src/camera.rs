//! Cameras (1.5): a webcam's pictures as RGBA [`Frame`]s for the
//! encoder.
//!
//! One trait, [`Camera`], over the platform's own capture API. On the
//! desktops it is [nokhwa]'s native backends — Media Foundation on
//! Windows, `AVFoundation` on macOS, V4L2 on Linux — opened at the size
//! closest to the size asked, and this module turns whatever the device
//! hands out (YUYV, NV12, MJPEG, RGB, BGR, grey) into RGBA. The phones
//! have a backend each (2.0): `camera2` and `avcapture`.
//!
//! [`Camera::frame`] blocks until the device's next picture: the
//! caller's thread is paced by the camera, never by a timer.
//!
//! [nokhwa]: https://crates.io/crates/nokhwa

use crate::yuv::{self, ColorSpec, Matrix, Plane, Range, Yuv420Layout};
use crate::{Frame, PixelFormat};

/// The frame rate asked of a camera; one without it gives its closest.
pub const WANTED_FPS: u32 = 30;

/// The names a phone's two cameras go by, in [`CameraInfo::name`] and
/// the log.
pub const FRONT: &str = "front";
pub const BACK: &str = "back";

/// A camera the system knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// What [`open`] takes.
    pub index: u32,
    /// The name the system gives it.
    pub name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CameraError {
    #[error("no camera found")]
    NoCamera,
    #[error("camera access was not allowed")]
    NotAllowed,
    #[error("cameras are not supported on this platform yet")]
    Unsupported,
    #[error("camera: {0}")]
    Backend(String),
    #[error("camera frame: {0}")]
    Decode(String),
}

/// An open camera. Not `Send`: some backends (`AVFoundation`, Media
/// Foundation) belong to the thread that opened them, so the thread
/// that reads a camera opens it.
pub trait Camera {
    /// The next picture, waiting for it. Timestamps are milliseconds
    /// since the camera opened.
    ///
    /// # Errors
    /// The device went away or sent something undecodable.
    fn frame(&mut self) -> Result<Frame, CameraError>;
    /// The next picture, waited for as in [`Camera::frame`] and let go
    /// without turning it into RGBA: nobody is looking.
    ///
    /// # Errors
    /// The device went away.
    fn skip(&mut self) -> Result<(), CameraError> {
        let frame = self.frame()?;
        self.recycle(frame.data);
        Ok(())
    }
    /// A frame's pixels, done with, for the next [`Camera::frame`] to
    /// write over.
    fn recycle(&mut self, _data: Vec<u8>) {}
    /// The size the device delivers.
    fn size(&self) -> (u32, u32);
    /// The device's name, for the log.
    fn name(&self) -> &str;
    /// The heights the device can deliver, tallest first (empty when it
    /// will not say).
    fn heights(&mut self) -> Vec<u32>;
    /// How it was opened, for the log and telemetry ("1280x720 30 fps
    /// Nv12").
    fn mode(&self) -> String;
}

// ── Pixel formats ───────────────────────────────────────────────────────

/// What a camera's buffer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawFormat {
    /// Packed 4:2:2, `Y0 U Y1 V`.
    Yuyv,
    /// 4:2:0, a Y plane then interleaved `U V`.
    Nv12,
    /// One JPEG a frame.
    Mjpeg,
    Rgb,
    Bgr,
    Gray,
}

/// What webcams send: BT.601, limited range.
const WEBCAM_COLOR: ColorSpec = ColorSpec {
    matrix: Matrix::Bt601,
    range: Range::Limited,
};

/// One camera buffer as tightly packed RGBA, `width × height × 4`,
/// written over `out` (a buffer the camera reuses: a fresh 3.7 MB at
/// 720p a frame, pushed a pixel at a time, cost more than the
/// conversion). Returns the picture's size; an MJPEG frame carries its
/// own size, which wins over the one given.
///
/// # Errors
/// The buffer is shorter than its format and size need, or its JPEG
/// does not decode.
pub fn to_rgba_into(
    format: RawFormat,
    width: u32,
    height: u32,
    data: &[u8],
    out: &mut Vec<u8>,
) -> Result<(u32, u32), CameraError> {
    let (w, h) = (width as usize, height as usize);
    let short = |need: usize| {
        CameraError::Decode(format!(
            "{format:?} {width}x{height}: {} bytes, {need} needed",
            data.len()
        ))
    };
    let need = match format {
        RawFormat::Yuyv => w * h * 2,
        RawFormat::Nv12 => w * h + w.div_ceil(2) * 2 * h.div_ceil(2),
        RawFormat::Rgb | RawFormat::Bgr => w * h * 3,
        RawFormat::Gray => w * h,
        RawFormat::Mjpeg => return decode_mjpeg(data, out),
    };
    if data.len() < need || (format == RawFormat::Yuyv && w % 2 != 0) {
        return Err(short(need));
    }
    // Every byte is written below: a buffer of the same size is reused
    // as it stands, never zeroed first.
    out.resize(w * h * 4, 0);
    match format {
        RawFormat::Yuyv => {
            yuv::yuyv_to_rgba_into(&data[..need], WEBCAM_COLOR, out)
                .map_err(CameraError::Decode)?;
        }
        RawFormat::Nv12 => {
            // Rows without padding; an odd width still has whole chroma
            // pairs.
            let chroma = |offset: usize| Plane {
                offset: w * h + offset,
                row_stride: w.div_ceil(2) * 2,
                pixel_stride: 2,
            };
            let layout = Yuv420Layout {
                y: Plane {
                    offset: 0,
                    row_stride: w,
                    pixel_stride: 1,
                },
                u: chroma(0),
                v: chroma(1),
                crop_x: 0,
                crop_y: 0,
                width,
                height,
                step: 1,
            };
            yuv::to_rgba_into(data, &layout, WEBCAM_COLOR, out, None)
                .map_err(CameraError::Decode)?;
        }
        RawFormat::Rgb | RawFormat::Bgr => {
            let bgr = format == RawFormat::Bgr;
            for (src, dst) in data[..need]
                .as_chunks::<3>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0)
            {
                let (r, b) = if bgr {
                    (src[2], src[0])
                } else {
                    (src[0], src[2])
                };
                dst.copy_from_slice(&[r, src[1], b, 255]);
            }
        }
        RawFormat::Gray => {
            for (&g, dst) in data[..need].iter().zip(out.as_chunks_mut::<4>().0) {
                dst.copy_from_slice(&[g, g, g, 255]);
            }
        }
        RawFormat::Mjpeg => unreachable!("decoded above"),
    }
    Ok((width, height))
}

/// One JPEG into `out`, sized to it; the picture's size.
fn decode_mjpeg(data: &[u8], out: &mut Vec<u8>) -> Result<(u32, u32), CameraError> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    use zune_jpeg::JpegDecoder;

    let failed = |e| CameraError::Decode(format!("MJPEG: {e:?}"));
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().map_err(failed)?;
    let (Some(info), Some(len)) = (decoder.info(), decoder.output_buffer_size()) else {
        return Err(CameraError::Decode("MJPEG: no header".into()));
    };
    out.resize(len, 0);
    decoder.decode_into(out).map_err(failed)?;
    Ok((u32::from(info.width), u32::from(info.height)))
}

// ── Picking a format ────────────────────────────────────────────────────

/// One size, rate and pixel format a device lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub format: RawFormat,
}

/// The offer to open for `height` at `fps`: the first of
/// [`rank_formats`]. `None` when nothing is listed. The tests' handle
/// on the ranking; `open` walks the ranking itself.
#[cfg(test)]
#[must_use]
pub fn choose_format(offers: &[Offer], height: u32, fps: u32) -> Option<usize> {
    rank_formats(offers, height, fps).first().copied()
}

/// Every offer, best first, for `height` at `fps`: a smooth rate first
/// (a USB 2 camera gives 720p uncompressed at ~10 fps, MJPEG at 30),
/// then the smallest size at least as tall as asked (else the tallest
/// there is), then 16:9, then the rate nearest `fps`, then the
/// cheapest pixels to turn into RGBA (NV12 and YUYV before MJPEG). The
/// next one is the one to try when a device refuses the first.
#[must_use]
pub fn rank_formats(offers: &[Offer], height: u32, fps: u32) -> Vec<usize> {
    let smooth = |o: &Offer| o.fps >= 24;
    let cost = |f: RawFormat| match f {
        RawFormat::Nv12 => 0,
        RawFormat::Yuyv => 1,
        RawFormat::Mjpeg => 2,
        RawFormat::Rgb | RawFormat::Bgr => 3,
        RawFormat::Gray => 4,
    };
    let mut order: Vec<usize> = (0..offers.len()).collect();
    order.sort_by_key(|&i| {
        let o = &offers[i];
        let size = if o.height >= height {
            (0, o.height - height)
        } else {
            (1, height - o.height)
        };
        // How far from 16:9, in thousandths.
        let aspect = (i64::from(o.width) * 9_000 / i64::from(o.height.max(1)) - 16_000).abs();
        (
            !smooth(o),
            size,
            aspect,
            o.fps.abs_diff(fps),
            cost(o.format),
        )
    });
    order
}

// ── The desktops: nokhwa ────────────────────────────────────────────────

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod desktop {
    use std::time::Instant;

    use nokhwa::utils::{
        ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
    };

    use super::{to_rgba_into, CameraError, CameraInfo, RawFormat, WANTED_FPS};
    use crate::{Frame, PixelFormat};

    /// Every pixel format `to_rgba_into` reads. nokhwa's own lists leave
    /// one out or another (its RGBA decoder's has no GRAY), and a
    /// request only takes formats in its list: a camera whose formats
    /// all fell outside it would not open even to be listed.
    const READABLE: &[FrameFormat] = &[
        FrameFormat::MJPEG,
        FrameFormat::YUYV,
        FrameFormat::NV12,
        FrameFormat::GRAY,
        FrameFormat::RAWRGB,
        FrameFormat::RAWBGR,
    ];

    fn request(kind: RequestedFormatType) -> RequestedFormat<'static> {
        RequestedFormat::with_formats(kind, READABLE)
    }

    fn backend_error(e: &nokhwa::NokhwaError) -> CameraError {
        let text = e.to_string();
        let lower = text.to_lowercase();
        if lower.contains("permission") || lower.contains("denied") || lower.contains("authoriz") {
            CameraError::NotAllowed
        } else {
            CameraError::Backend(text)
        }
    }

    /// The camera would not open even to list its formats: none of
    /// them is one `to_rgba_into` reads (the backend logged what it skipped
    /// just before), or the device is busy or gone. Its name goes in
    /// the log, so a user's log says which camera it was.
    fn unusable(index: u32, e: &nokhwa::NokhwaError) -> CameraError {
        let name = list()
            .ok()
            .and_then(|all| all.into_iter().find(|c| c.index == index))
            .map_or_else(|| format!("camera {index}"), |c| c.name);
        log::warn!("camera: {name} has no format baucord can open: {e}");
        backend_error(e)
    }

    pub fn list() -> Result<Vec<CameraInfo>, CameraError> {
        let found = nokhwa::query(ApiBackend::Auto).map_err(|e| backend_error(&e))?;
        Ok(found
            .into_iter()
            .filter_map(|c| match c.index() {
                CameraIndex::Index(i) => Some(CameraInfo {
                    index: *i,
                    name: c.human_name(),
                }),
                CameraIndex::String(_) => None,
            })
            .collect())
    }

    /// macOS asks the user once, the first time any camera is opened;
    /// the answer comes on a callback. Elsewhere there is nothing to ask.
    #[cfg(target_os = "macos")]
    fn ask_access() -> Result<(), CameraError> {
        if nokhwa::nokhwa_check() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        nokhwa::nokhwa_initialize(move |granted| {
            let _ = tx.send(granted);
        });
        // The prompt waits on the person: a minute is plenty.
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(true) => Ok(()),
            _ => Err(CameraError::NotAllowed),
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[allow(clippy::unnecessary_wraps)]
    fn ask_access() -> Result<(), CameraError> {
        Ok(())
    }

    pub struct NokhwaCamera {
        camera: nokhwa::Camera,
        name: String,
        mode: String,
        size: (u32, u32),
        format: RawFormat,
        opened: Instant,
        /// The last frame's pixels, given back (`recycle`).
        spare: Option<Vec<u8>>,
    }

    /// Every size the device lists, tallest first, without opening a
    /// stream (Settings → Camera's sizes).
    pub fn heights_of(index: u32) -> Result<Vec<u32>, CameraError> {
        ask_access()?;
        let mut camera = nokhwa::Camera::new(
            CameraIndex::Index(index),
            request(RequestedFormatType::None),
        )
        .map_err(|e| backend_error(&e))?;
        Ok(heights(&mut camera))
    }

    fn heights(camera: &mut nokhwa::Camera) -> Vec<u32> {
        let mut out: Vec<u32> = listed(camera).iter().map(CameraFormat::height).collect();
        out.sort_unstable_by(|a, b| b.cmp(a));
        out.dedup();
        out
    }

    /// What the device lists, every size and rate, each once.
    fn listed(camera: &mut nokhwa::Camera) -> Vec<CameraFormat> {
        #[cfg(target_os = "windows")]
        let formats = windows_formats(camera);
        #[cfg(not(target_os = "windows"))]
        let formats = camera.compatible_camera_formats().unwrap_or_default();
        #[cfg(target_os = "macos")]
        let formats = mac_formats(camera, formats);
        // Each once, in the device's order (ties in the ranking go to
        // the one listed first).
        let mut seen = std::collections::HashSet::new();
        formats.into_iter().filter(|f| seen.insert(*f)).collect()
    }

    /// nokhwa 0.10's Media Foundation backend stops listing after a
    /// camera's first two pixel formats ("TODO: Update as we get more
    /// frame formats!"), and lists a mode once per rate field, three
    /// times. A camera that offers NV12, YUY2, then MJPEG never showed
    /// its MJPEG modes, which on USB 2 are the only smooth 720p and
    /// 1080p, so it opened at 480p. Each readable format asked
    /// for on its own.
    #[cfg(target_os = "windows")]
    fn windows_formats(camera: &mut nokhwa::Camera) -> Vec<CameraFormat> {
        let mut all = Vec::new();
        for &format in READABLE {
            for (res, rates) in camera
                .compatible_list_by_resolution(format)
                .unwrap_or_default()
            {
                all.extend(
                    rates
                        .into_iter()
                        .map(|fps| CameraFormat::new(res, format, fps)),
                );
            }
        }
        all
    }

    /// nokhwa 0.10's `AVFoundation` backend lists, under each pixel
    /// format, the sizes of the *other* formats (its
    /// `compatible_list_by_resolution` filters with `!=`): a camera with
    /// one format — a C920 on a Mac — lists nothing, and the camera
    /// opened at whatever came first (160×90). Asked for a format that
    /// no camera there has (BGR), the same filter hands back every size
    /// and rate. `AVFoundation` converts frames to the pixel format the
    /// output asks, so each is offered as YUYV, which is what the
    /// output is then set to; a fixed nokhwa lists them properly and
    /// these only repeat them.
    #[cfg(target_os = "macos")]
    fn mac_formats(camera: &mut nokhwa::Camera, listed: Vec<CameraFormat>) -> Vec<CameraFormat> {
        let mut all: Vec<CameraFormat> = listed
            .into_iter()
            .map(|f| CameraFormat::new(f.resolution(), FrameFormat::YUYV, f.frame_rate()))
            .collect();
        if let Ok(map) = camera.compatible_list_by_resolution(FrameFormat::RAWBGR) {
            for (res, rates) in map {
                all.extend(
                    rates
                        .into_iter()
                        .map(|fps| CameraFormat::new(res, FrameFormat::YUYV, fps)),
                );
            }
        }
        all.sort_by_key(|f| (f.width(), f.height(), f.frame_rate()));
        all.dedup_by_key(|f| (f.width(), f.height(), f.frame_rate()));
        all
    }

    fn raw_of(format: FrameFormat) -> RawFormat {
        match format {
            FrameFormat::MJPEG => RawFormat::Mjpeg,
            FrameFormat::YUYV => RawFormat::Yuyv,
            FrameFormat::NV12 => RawFormat::Nv12,
            FrameFormat::GRAY => RawFormat::Gray,
            FrameFormat::RAWRGB => RawFormat::Rgb,
            FrameFormat::RAWBGR => RawFormat::Bgr,
        }
    }

    pub fn open(index: u32, height: u32) -> Result<NokhwaCamera, CameraError> {
        ask_access()?;
        // The device's own list, and our pick from it (`choose_format`).
        // nokhwa's `Closest` wants the pixel format and the exact size
        // it was given, which a Mac camera's list (NV12/YUYV, no MJPEG)
        // never has: 1.5's first 720p build could not open one.
        let listed = {
            let mut camera = nokhwa::Camera::new(
                CameraIndex::Index(index),
                request(RequestedFormatType::None),
            )
            .map_err(|e| unusable(index, &e))?;
            listed(&mut camera)
        };
        let offers: Vec<super::Offer> = listed
            .iter()
            .map(|f| super::Offer {
                width: f.width(),
                height: f.height(),
                fps: f.frame_rate(),
                format: raw_of(f.format()),
            })
            .collect();
        // Best first; a device may refuse one it listed (a rate it
        // rounds), so the next is tried, a few at most. A device that
        // lists nothing opens at whatever it starts with.
        let mut camera = None;
        let mut last_error = None;
        for i in super::rank_formats(&offers, height, WANTED_FPS)
            .into_iter()
            .take(6)
        {
            match nokhwa::Camera::new(
                CameraIndex::Index(index),
                request(RequestedFormatType::Exact(listed[i])),
            ) {
                Ok(c) => {
                    camera = Some(c);
                    break;
                }
                Err(e) => {
                    log::info!("camera: {} refused: {e}", listed[i]);
                    last_error = Some(e);
                }
            }
        }
        let mut camera = match (camera, last_error) {
            (Some(c), _) => c,
            (None, Some(e)) => return Err(backend_error(&e)),
            (None, None) => nokhwa::Camera::new(
                CameraIndex::Index(index),
                request(RequestedFormatType::None),
            )
            .map_err(|e| backend_error(&e))?,
        };
        camera.open_stream().map_err(|e| backend_error(&e))?;
        let format = camera.camera_format();
        let raw = raw_of(format.format());
        let name = camera.info().human_name();
        let mode = format!(
            "{}x{} {} fps {:?}",
            format.width(),
            format.height(),
            format.frame_rate(),
            raw
        );
        log::info!("camera: {name} opened at {mode}");
        Ok(NokhwaCamera {
            mode,
            size: (format.width(), format.height()),
            camera,
            name,
            format: raw,
            opened: Instant::now(),
            spare: None,
        })
    }

    impl super::Camera for NokhwaCamera {
        fn frame(&mut self) -> Result<Frame, CameraError> {
            let buffer = self.camera.frame().map_err(|e| backend_error(&e))?;
            let res = buffer.resolution();
            let mut data = self.spare.take().unwrap_or_default();
            let (width, height) = to_rgba_into(
                self.format,
                res.width(),
                res.height(),
                buffer.buffer(),
                &mut data,
            )?;
            self.size = (width, height);
            Ok(Frame {
                data,
                width,
                height,
                timestamp_ms: u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX),
                format: PixelFormat::Rgba,
            })
        }

        fn skip(&mut self) -> Result<(), CameraError> {
            self.camera
                .frame()
                .map(|_| ())
                .map_err(|e| backend_error(&e))
        }

        fn recycle(&mut self, data: Vec<u8>) {
            self.spare = Some(data);
        }

        fn size(&self) -> (u32, u32) {
            self.size
        }

        fn name(&self) -> &str {
            &self.name
        }

        fn heights(&mut self) -> Vec<u32> {
            heights(&mut self.camera)
        }

        fn mode(&self) -> String {
            self.mode.clone()
        }
    }

    impl Drop for NokhwaCamera {
        fn drop(&mut self) {
            let _ = self.camera.stop_stream();
        }
    }
}

/// The cameras the system knows of, in its order. A phone has two, by
/// the names `"front"` and `"back"`, front first.
///
/// # Errors
/// The platform's camera API failed.
pub fn list_cameras() -> Result<Vec<CameraInfo>, CameraError> {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        desktop::list()
    }
    #[cfg(target_os = "android")]
    {
        crate::camera2::list()
    }
    #[cfg(target_os = "ios")]
    {
        Ok(crate::avcapture::list())
    }
}

/// Open camera `index` (a [`CameraInfo::index`]) at the size closest
/// to `height` (16:9, 30 fps); on macOS this may show the system's
/// permission prompt and wait for the answer. A phone has asked by now,
/// and `height` is its picture's short side, however it is held.
///
/// # Errors
/// No such camera, access refused, or the device would not start.
pub fn open(index: u32, height: u32) -> Result<Box<dyn Camera>, CameraError> {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        Ok(Box::new(desktop::open(index, height)?))
    }
    #[cfg(target_os = "android")]
    {
        Ok(Box::new(crate::camera2::open(index, height)?))
    }
    #[cfg(target_os = "ios")]
    {
        Ok(Box::new(crate::avcapture::open(index, height)?))
    }
}

/// The heights camera `index` can deliver, tallest first.
///
/// # Errors
/// No such camera, or access refused.
pub fn heights(index: u32) -> Result<Vec<u32>, CameraError> {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        desktop::heights_of(index)
    }
    #[cfg(target_os = "android")]
    {
        crate::camera2::heights(index)
    }
    #[cfg(target_os = "ios")]
    {
        crate::avcapture::heights(index)
    }
}

/// Shrink a frame by whole steps, its short side no shorter than
/// `lines`, as RGBA in `out`, for the self-view; with `mirror`, flipped
/// left to right as it is written. Returns the picture's width and
/// height. Nearest-neighbour. By the short side, as the tile it fills is
/// a square, and an upright phone's is its width.
///
/// `out` is the caller's to keep: one that already has the picture's
/// size is written over as it is, so a self-view at the camera's own
/// rate allocates nothing (it was a new megabyte for every picture,
/// and a second pass over it for the mirror).
pub fn downscale_rgba_into(
    frame: &Frame,
    lines: u32,
    mirror: bool,
    out: &mut Vec<u8>,
) -> (u32, u32) {
    let step = (frame.width.min(frame.height) / lines.max(1)).max(1);
    let (width, height) = (frame.width / step, frame.height / step);
    let (w, h, step) = (width as usize, height as usize, step as usize);
    if frame.format == PixelFormat::Nv12 {
        out.resize(w * h * 4, 0);
        let size = (frame.width, frame.height);
        if let Err(e) = crate::nv12::to_rgba_into(&frame.data, size, step, mirror, out) {
            log::warn!("camera: the self-view has no picture: {e}");
            return (0, 0);
        }
        return (width, height);
    }
    let src_row = frame.width as usize * 4;
    let swap = frame.format != PixelFormat::Rgba;
    out.resize(w * h * 4, 0);
    if w == 0 {
        return (width, height);
    }
    for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
        let start = y * step * src_row;
        // A buffer shorter than its size says (never from our own
        // cameras) leaves the rest black, as it always did.
        let Some(src) = frame.data.get(start..start + src_row) else {
            for px in row.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[0, 0, 0, 255]);
            }
            continue;
        };
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let from = if mirror { w - 1 - x } else { x } * step * 4;
            let s = &src[from..from + 4];
            if swap {
                px.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
            } else {
                px.copy_from_slice(s);
            }
        }
    }
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`to_rgba_into`] into a buffer of its own.
    fn to_rgba(
        format: RawFormat,
        width: u32,
        height: u32,
        data: &[u8],
    ) -> Result<(Vec<u8>, u32, u32), CameraError> {
        let mut out = Vec::new();
        let (w, h) = to_rgba_into(format, width, height, data, &mut out)?;
        Ok((out, w, h))
    }

    #[test]
    fn a_reused_buffer_is_written_over_whole_and_keeps_its_allocation() {
        let mut out = vec![7u8; 16];
        let before = out.as_ptr();
        to_rgba_into(RawFormat::Gray, 2, 2, &[1, 2, 3, 4], &mut out).unwrap();
        assert_eq!(
            out,
            [1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255]
        );
        assert_eq!(out.as_ptr(), before, "the same allocation, not a new one");
    }

    /// The conversion a camera frame went through before it took the
    /// decoders' row paths: BT.601 limited range in Q8, a pixel at a time.
    fn reference(y: u8, u: u8, v: u8) -> [u8; 4] {
        let luma = (i32::from(y) - 16) * 298;
        let (cb, cr) = (i32::from(u) - 128, i32::from(v) - 128);
        [
            luma + 409 * cr,
            luma - 100 * cb - 208 * cr,
            luma + 516 * cb,
            255 << 8,
        ]
        .map(|x| ((x + 128) >> 8).clamp(0, 255) as u8)
    }

    /// The row paths round in Q14 and the old conversion in Q8, so a
    /// channel may differ by one step. Never by more, for any sample.
    const TOLERANCE: u8 = 1;

    fn assert_close(got: &[u8], want: &[u8], what: &str) {
        assert_eq!(got.len(), want.len(), "{what}");
        if let Some(i) = (0..got.len()).find(|&i| got[i].abs_diff(want[i]) > TOLERANCE) {
            panic!("{what}: byte {i} is {}, was {}", got[i], want[i]);
        }
    }

    #[test]
    fn every_yuv_sample_converts_as_it_did() {
        // Every Y for every U and V, as YUYV: 256 × 256 rows of 256.
        let mut src = vec![0u8; 512];
        let (mut got, mut want) = (Vec::new(), vec![0u8; 1024]);
        for u in 0..=255u8 {
            for v in 0..=255u8 {
                for y in 0..128u8 {
                    let at = usize::from(y) * 4;
                    src[at..at + 4].copy_from_slice(&[2 * y, u, 2 * y + 1, v]);
                }
                for y in 0..=255u8 {
                    let at = usize::from(y) * 4;
                    want[at..at + 4].copy_from_slice(&reference(y, u, v));
                }
                to_rgba_into(RawFormat::Yuyv, 256, 1, &src, &mut got).unwrap();
                assert_close(&got, &want, "YUYV");
            }
        }
    }

    #[test]
    fn nv12_pictures_convert_as_they_did_whatever_their_size() {
        for (w, h) in [(1280usize, 720usize), (640, 480), (7, 5), (6, 3), (1, 1)] {
            let stride = w.div_ceil(2) * 2;
            let len = w * h + stride * h.div_ceil(2);
            let mut lcg = 1u32;
            let src: Vec<u8> = (0..len)
                .map(|_| {
                    lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (lcg >> 24) as u8
                })
                .collect();
            let want: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let (row, col) = (i / w, i % w);
                    let uv = w * h + row / 2 * stride + col / 2 * 2;
                    reference(src[i], src[uv], src[uv + 1])
                })
                .collect();
            let (got, ..) = to_rgba(RawFormat::Nv12, w as u32, h as u32, &src).unwrap();
            assert_close(&got, &want, &format!("NV12 {w}x{h}"));
        }
    }

    /// A 16×8 baseline JPEG: the left half dark, the right half light.
    const JPEG: &[u8] = include_bytes!("../tests/data/16x8.jpg");

    #[test]
    fn an_mjpeg_frame_is_written_into_the_kept_buffer() {
        let mut fresh = Vec::new();
        // The JPEG's own size wins over the one given.
        let size = to_rgba_into(RawFormat::Mjpeg, 640, 480, JPEG, &mut fresh).unwrap();
        assert_eq!((size, fresh.len()), ((16, 8), 16 * 8 * 4));
        assert!(fresh[0] < 60 && fresh[15 * 4] > 200, "dark, then light");

        let mut kept = vec![9u8; 64 * 64 * 4];
        let before = kept.as_ptr();
        to_rgba_into(RawFormat::Mjpeg, 640, 480, JPEG, &mut kept).unwrap();
        assert_eq!(kept.as_ptr(), before, "the same allocation, not a new one");
        assert_eq!(kept, fresh, "nothing left of what it held");
    }

    #[test]
    fn nv12_rows_read_their_own_luma_and_their_pair_of_chroma_rows() {
        // 2x4: rows 0-1 share one chroma pair (neutral), rows 2-3 the
        // next (strong V: red). Each row's luma is its own.
        let data = [235, 235, 16, 16, 235, 235, 81, 81, 128, 128, 90, 240];
        let (rgba, ..) = to_rgba(RawFormat::Nv12, 2, 4, &data).unwrap();
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255], "row 0");
        assert_eq!(&rgba[8..12], &[0, 0, 0, 255], "row 1");
        assert!(
            rgba[24] > 240 && rgba[25] < 10,
            "row 3 is red: {:?}",
            &rgba[24..28]
        );
    }

    #[test]
    fn yuyv_grey_and_colours_land_where_bt601_puts_them() {
        // Two pixels of mid grey (Y 126, no colour), as a camera sends
        // a blank wall.
        let (rgba, w, h) = to_rgba(RawFormat::Yuyv, 2, 1, &[126, 128, 126, 128]).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(&rgba[..4], &[128, 128, 128, 255]);
        assert_eq!(&rgba[4..], &[128, 128, 128, 255]);
        // Studio white and black.
        let (white, ..) = to_rgba(RawFormat::Yuyv, 2, 1, &[235, 128, 16, 128]).unwrap();
        assert_eq!(&white[..4], &[255, 255, 255, 255]);
        assert_eq!(&white[4..], &[0, 0, 0, 255]);
        // Strong V: red.
        let (red, ..) = to_rgba(RawFormat::Yuyv, 2, 1, &[81, 90, 81, 240]).unwrap();
        assert!(red[0] > 240 && red[1] < 10 && red[2] < 10, "{red:?}");
    }

    #[test]
    fn nv12_shares_one_chroma_pair_per_two_by_two() {
        // 2x2: four luma, one U/V pair.
        let data = [235, 235, 16, 16, 128, 128];
        let (rgba, ..) = to_rgba(RawFormat::Nv12, 2, 2, &data).unwrap();
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 0, 255]);
    }

    #[test]
    fn rgb_bgr_and_grey_expand_to_rgba() {
        let (rgb, ..) = to_rgba(RawFormat::Rgb, 1, 1, &[1, 2, 3]).unwrap();
        assert_eq!(rgb, [1, 2, 3, 255]);
        let (bgr, ..) = to_rgba(RawFormat::Bgr, 1, 1, &[1, 2, 3]).unwrap();
        assert_eq!(bgr, [3, 2, 1, 255]);
        let (g, ..) = to_rgba(RawFormat::Gray, 1, 1, &[9]).unwrap();
        assert_eq!(g, [9, 9, 9, 255]);
    }

    #[test]
    fn a_short_buffer_is_an_error_not_a_panic() {
        assert!(to_rgba(RawFormat::Yuyv, 4, 4, &[0; 10]).is_err());
        assert!(to_rgba(RawFormat::Nv12, 4, 4, &[0; 10]).is_err());
        assert!(to_rgba(RawFormat::Mjpeg, 4, 4, &[0; 10]).is_err());
    }

    fn offer(width: u32, height: u32, fps: u32, format: RawFormat) -> Offer {
        Offer {
            width,
            height,
            fps,
            format,
        }
    }

    #[test]
    fn a_mac_camera_without_mjpeg_opens_at_the_size_asked() {
        // What a C920 lists on macOS: no MJPEG, 16:9 and 4:3 sizes.
        let offers = [
            offer(640, 480, 30, RawFormat::Yuyv),
            offer(640, 360, 30, RawFormat::Yuyv),
            offer(1280, 720, 30, RawFormat::Nv12),
            offer(1280, 720, 30, RawFormat::Yuyv),
            offer(1920, 1080, 30, RawFormat::Nv12),
        ];
        assert_eq!(choose_format(&offers, 720, 30), Some(2));
        assert_eq!(choose_format(&offers, 1080, 30), Some(4));
        // 480p: 640x480 is exactly as tall; the shape only breaks ties.
        assert_eq!(choose_format(&offers, 480, 30), Some(0));
    }

    #[test]
    fn usb_2_takes_mjpeg_for_a_smooth_720p_and_a_small_camera_its_tallest() {
        let offers = [
            offer(1280, 720, 10, RawFormat::Yuyv),
            offer(1280, 720, 30, RawFormat::Mjpeg),
            offer(640, 360, 30, RawFormat::Yuyv),
        ];
        assert_eq!(choose_format(&offers, 720, 30), Some(1));
        let small = [
            offer(320, 240, 30, RawFormat::Yuyv),
            offer(160, 120, 30, RawFormat::Yuyv),
        ];
        assert_eq!(choose_format(&small, 720, 30), Some(0));
        // Only slow offers: still one.
        let slow = [offer(1280, 720, 10, RawFormat::Yuyv)];
        assert_eq!(choose_format(&slow, 720, 30), Some(0));
        assert_eq!(choose_format(&[], 720, 30), None);
    }

    #[test]
    fn the_ranking_puts_smooth_rates_first_and_keeps_every_offer() {
        let offers = [
            offer(160, 90, 30, RawFormat::Yuyv),
            offer(1280, 720, 30, RawFormat::Yuyv),
            offer(1280, 720, 5, RawFormat::Yuyv),
            offer(1920, 1080, 30, RawFormat::Yuyv),
        ];
        let order = rank_formats(&offers, 720, 30);
        assert_eq!(order, vec![1, 3, 0, 2]);
    }

    #[test]
    fn the_self_view_is_shrunk_by_whole_steps() {
        let frame = Frame {
            data: vec![7; 640 * 360 * 4],
            width: 640,
            height: 360,
            timestamp_ms: 0,
            format: PixelFormat::Rgba,
        };
        let mut px = Vec::new();
        let (w, h) = downscale_rgba_into(&frame, 180, false, &mut px);
        assert_eq!((w, h), (320, 180));
        assert_eq!(px.len(), 320 * 180 * 4);
        assert!(px.iter().all(|&b| b == 7));
    }

    #[test]
    fn the_self_view_is_never_softer_than_asked() {
        let frame = Frame {
            data: vec![7; 640 * 480 * 4],
            width: 640,
            height: 480,
            timestamp_ms: 0,
            format: PixelFormat::Rgba,
        };
        let mut px = Vec::new();
        assert_eq!(downscale_rgba_into(&frame, 360, false, &mut px), (640, 480));
        let big = Frame {
            data: vec![7; 1920 * 1080 * 4],
            width: 1920,
            height: 1080,
            ..frame
        };
        assert_eq!(downscale_rgba_into(&big, 360, false, &mut px), (640, 360));
        // A phone held upright: 720 wide, on a tile of one or two.
        let phone = Frame {
            data: vec![7; 720 * 1280 * 4],
            width: 720,
            height: 1280,
            ..big
        };
        for (lines, size) in [(1080, (720, 1280)), (480, (720, 1280)), (360, (360, 640))] {
            assert_eq!(downscale_rgba_into(&phone, lines, false, &mut px), size);
        }
    }

    /// A 4x2 frame whose pixels are numbered 0..8 in their red byte.
    fn numbered(format: PixelFormat) -> Frame {
        Frame {
            data: (0..8u8).flat_map(|i| [i, 100, 200, 255]).collect(),
            width: 4,
            height: 2,
            timestamp_ms: 0,
            format,
        }
    }

    fn reds(pixels: &[u8]) -> Vec<u8> {
        pixels.as_chunks::<4>().0.iter().map(|px| px[0]).collect()
    }

    #[test]
    fn the_self_view_takes_every_step_th_pixel_and_mirrors_each_row() {
        let mut px = Vec::new();
        // Whole size: a copy, then the same rows right to left.
        assert_eq!(
            downscale_rgba_into(&numbered(PixelFormat::Rgba), 2, false, &mut px),
            (4, 2)
        );
        assert_eq!(reds(&px), [0, 1, 2, 3, 4, 5, 6, 7]);
        downscale_rgba_into(&numbered(PixelFormat::Rgba), 2, true, &mut px);
        assert_eq!(reds(&px), [3, 2, 1, 0, 7, 6, 5, 4]);
        // Half size: columns 0 and 2 of row 0, and mirrored the other
        // way round — what flipping the small picture gave.
        assert_eq!(
            downscale_rgba_into(&numbered(PixelFormat::Rgba), 1, false, &mut px),
            (2, 1)
        );
        assert_eq!(reds(&px), [0, 2]);
        downscale_rgba_into(&numbered(PixelFormat::Rgba), 1, true, &mut px);
        assert_eq!(reds(&px), [2, 0]);
    }

    #[test]
    fn the_self_view_reads_bgra_and_writes_over_a_buffer_it_is_given_again() {
        let mut px = Vec::new();
        downscale_rgba_into(&numbered(PixelFormat::Bgra), 2, false, &mut px);
        assert_eq!(&px[..4], &[200, 100, 0, 255], "blue and red change places");
        // The same buffer again, for a picture of the same size: its
        // memory is the one written, nothing new.
        let before = px.as_ptr();
        downscale_rgba_into(&numbered(PixelFormat::Rgba), 2, false, &mut px);
        assert_eq!(px.as_ptr(), before);
        assert_eq!(&px[..4], &[0, 100, 200, 255]);
    }

    #[test]
    fn the_self_view_of_a_phone_is_made_at_its_own_size() {
        // White, 640x480 upright, at 240 lines: every second pixel.
        let mut frame = Frame {
            data: vec![128; crate::nv12::len(480, 640)],
            width: 480,
            height: 640,
            timestamp_ms: 0,
            format: PixelFormat::Nv12,
        };
        frame.data[..480 * 640].fill(235);
        let mut px = Vec::new();
        assert_eq!(downscale_rgba_into(&frame, 240, true, &mut px), (240, 320));
        assert_eq!(px, vec![255; 240 * 320 * 4]);
        frame.data.pop();
        assert_eq!(downscale_rgba_into(&frame, 240, true, &mut px), (0, 0));
    }

    #[test]
    fn a_short_frame_leaves_the_missing_rows_black_not_a_panic() {
        let mut frame = numbered(PixelFormat::Rgba);
        frame.data.truncate(4 * 4); // one row of two
        let mut px = vec![9; 3];
        assert_eq!(downscale_rgba_into(&frame, 2, false, &mut px), (4, 2));
        assert_eq!(reds(&px), [0, 1, 2, 3, 0, 0, 0, 0]);
        assert_eq!(&px[16..20], &[0, 0, 0, 255]);
        // No width: no pixels.
        frame.width = 0;
        assert_eq!(downscale_rgba_into(&frame, 2, false, &mut px).0, 0);
        assert!(px.is_empty());
    }
}
