//! The iPhone's cameras (`AVCaptureSession`) as a [`Camera`].
//!
//! One session, one input, one video output. The output calls a
//! delegate on a queue of its own, which keeps the newest picture and
//! rings; [`Camera::frame`] waits for the ring on the camera thread and
//! copies the picture out. iOS turns the pictures itself: the
//! connection is told which way up the screen is, and hands them over
//! upright. While no camera is open nothing of this runs: no thread, no
//! timer, no session.
//!
//! The permission is asked for by the host, before the camera thread is
//! told to start (`Hooks::ask_camera`): the prompt's answer comes on a
//! callback.

use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use log::{info, warn};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureOutput,
    AVCaptureSession, AVCaptureSessionPreset, AVCaptureSessionPreset1280x720,
    AVCaptureSessionPreset1920x1080, AVCaptureSessionPreset640x480, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_foundation::{CFRetained, CFType};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use crate::camera::{Camera, CameraError, CameraInfo, BACK, FRONT};
use crate::nv12::{self, CameraPlanes};
use crate::upright::{Pace, Turn, PHONE_FPS};
use crate::yuv::{ColorSpec, Matrix, Range};
use crate::{Frame, PixelFormat};

/// How long the camera may say nothing before it is taken as gone.
const SILENT: Duration = Duration::from_secs(5);
/// What the pictures are asked for in: what the camera and the encoder
/// both work in, every iPhone's. BGRA was converted twice.
const PICTURES: u32 = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
/// The sizes asked for, smallest first: long side, short side.
const SIZES: [(u32, u32); 3] = [(640, 480), (1280, 720), (1920, 1080)];

/// The preset that gives a picture `short` on its short side.
fn preset(short: u32) -> &'static AVCaptureSessionPreset {
    // SAFETY: immutable constants of AVFoundation.
    unsafe {
        match short {
            1080 => AVCaptureSessionPreset1920x1080,
            720 => AVCaptureSessionPreset1280x720,
            _ => AVCaptureSessionPreset640x480,
        }
    }
}

/// Which way up the screen is, as `UIInterfaceOrientation` numbers it;
/// `AVCaptureVideoOrientation` numbers the same four the same way.
static SCREEN: AtomicIsize = AtomicIsize::new(1);

/// The screen was turned (`UIInterfaceOrientation`'s raw value). An
/// open camera follows from its next picture.
pub fn set_interface_orientation(orientation: isize) {
    if (1..=4).contains(&orientation) {
        SCREEN.store(orientation, Ordering::Relaxed);
    }
}

// ── The delegate ────────────────────────────────────────────────────────

/// A retained sample on its way from the output's queue to the camera
/// thread.
struct Sample(CFRetained<CMSampleBuffer>);

// SAFETY: Core Media's objects count their references atomically and may
// be used from any thread; one thread holds this one at a time (it moves
// through a mutex).
unsafe impl Send for Sample {}

/// Between the two threads: the newest picture, and the bell.
struct Slot {
    newest: Mutex<Option<Sample>>,
    ring: SyncSender<()>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Arc<Slot>]
    struct Pictures;

    // SAFETY: the class is an `NSObject` subclass, which is all the
    // protocol asks.
    unsafe impl NSObjectProtocol for Pictures {}

    // SAFETY: the method has the selector and signature the protocol
    // declares, and touches only what may be touched from any thread.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Pictures {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn picture(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            let slot = self.ivars();
            if let Ok(mut newest) = slot.newest.lock() {
                // SAFETY: a valid sample, retained past the call. At most
                // this one is held, so the output's pool never runs dry.
                *newest = Some(Sample(unsafe { CFRetained::retain(NonNull::from(sample)) }));
            }
            let _ = slot.ring.try_send(());
        }
    }
);

impl Pictures {
    fn new(slot: Arc<Slot>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(slot);
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

// ── What cameras there are ──────────────────────────────────────────────

fn device(front: bool) -> Option<Retained<AVCaptureDevice>> {
    let position = if front {
        AVCaptureDevicePosition::Front
    } else {
        AVCaptureDevicePosition::Back
    };
    // SAFETY: constants of AVFoundation, and a class method that may be
    // called from any thread.
    unsafe {
        AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            Some(AVMediaTypeVideo?),
            position,
        )
    }
}

/// The front camera first: the one a call starts with.
pub fn list() -> Vec<CameraInfo> {
    [(true, FRONT), (false, BACK)]
        .into_iter()
        .filter(|(front, _)| device(*front).is_some())
        .zip(0u32..)
        .map(|((_, name), index)| CameraInfo {
            index,
            name: name.to_string(),
        })
        .collect()
}

/// The heights `device` can deliver, tallest first.
fn heights_of(device: &AVCaptureDevice) -> Vec<u32> {
    SIZES
        .iter()
        .rev()
        .map(|&(_, short)| short)
        // SAFETY: a valid device and a constant of AVFoundation.
        .filter(|short| unsafe { device.supportsAVCaptureSessionPreset(preset(*short)) })
        .collect()
}

/// The heights camera `index` can deliver, tallest first.
pub fn heights(index: u32) -> Result<Vec<u32>, CameraError> {
    let info = list()
        .into_iter()
        .nth(index as usize)
        .ok_or(CameraError::NoCamera)?;
    let device = device(info.name == FRONT).ok_or(CameraError::NoCamera)?;
    Ok(heights_of(&device))
}

// ── An open camera ──────────────────────────────────────────────────────

pub struct AvCamera {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    connection: Retained<AVCaptureConnection>,
    _delegate: Retained<Pictures>,
    _queue: DispatchRetained<DispatchQueue>,
    slot: Arc<Slot>,
    rang: Receiver<()>,
    name: &'static str,
    /// Its long and its short side, held upright or sideways.
    size: (u32, u32),
    /// What it could be opened at, tallest first.
    heights: Vec<u32>,
    /// What the connection was last told ([`SCREEN`]).
    orientation: isize,
    opened: Instant,
    pace: Pace,
    spare: Option<Vec<u8>>,
}

impl Drop for AvCamera {
    fn drop(&mut self) {
        // SAFETY: a running session we own, on the thread that started
        // it. The call returns once the capture has stopped.
        unsafe {
            self.output.setSampleBufferDelegate_queue(None, None);
            self.session.stopRunning();
        }
    }
}

/// Asks for the camera: iOS shows its prompt once, and answers at once
/// after that. `then` runs on a thread of the system's.
pub fn ask_access(then: impl FnOnce(bool) + Send + 'static) {
    let then = Mutex::new(Some(then));
    let answered = RcBlock::new(move |granted: Bool| {
        if let Some(then) = then.lock().ok().and_then(|mut then| then.take()) {
            then(granted.as_bool());
        }
    });
    // SAFETY: a constant of AVFoundation and a class method that may be
    // called from any thread; the block is `'static` and what it holds
    // may be sent.
    unsafe {
        if let Some(video) = AVMediaTypeVideo {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answered);
        }
    }
}

/// Whether the person allowed the camera: the host has asked by now.
fn allowed() -> bool {
    // SAFETY: a constant of AVFoundation and a class method that may be
    // called from any thread.
    unsafe {
        AVMediaTypeVideo.is_some_and(|video| {
            AVCaptureDevice::authorizationStatusForMediaType(video)
                == AVAuthorizationStatus::Authorized
        })
    }
}

/// Camera `index`, at the smallest size whose short side is `short`, or
/// the largest it has.
pub fn open(index: u32, short: u32) -> Result<AvCamera, CameraError> {
    if !allowed() {
        return Err(CameraError::NotAllowed);
    }
    let info = list()
        .into_iter()
        .nth(index as usize)
        .ok_or(CameraError::NoCamera)?;
    let front = info.name == FRONT;
    let refused = |what: &str| CameraError::Backend(format!("{what} refused"));
    let device = device(front).ok_or(CameraError::NoCamera)?;
    let heights = heights_of(&device);
    let size = SIZES
        .into_iter()
        .filter(|(_, s)| heights.contains(s))
        .find(|(_, s)| *s >= short)
        .or_else(|| SIZES.into_iter().rev().find(|(_, s)| heights.contains(s)))
        .unwrap_or(SIZES[0]);

    let (ring, rang) = sync_channel(1);
    let slot = Arc::new(Slot {
        newest: Mutex::new(None),
        ring,
    });
    let delegate = Pictures::new(Arc::clone(&slot));
    let queue = DispatchQueue::new("dev.baucord.camera", None);

    // SAFETY (this block): objects made here and used on this thread
    // until the session runs. Every `add` and every preset is asked for
    // first, which is what keeps AVFoundation from throwing. The delegate
    // and its queue live as long as the output (`AvCamera`).
    let (session, output, connection) = unsafe {
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
            .map_err(|e| CameraError::Backend(e.localizedDescription().to_string()))?;
        let session = AVCaptureSession::new();
        session.beginConfiguration();
        if !session.canAddInput(&input) {
            return Err(refused("camera input"));
        }
        session.addInput(&input);
        // After the input: what may be set depends on its camera.
        if session.canSetSessionPreset(preset(size.1)) {
            session.setSessionPreset(preset(size.1));
        }

        let output = AVCaptureVideoDataOutput::new();
        let key: &NSString = {
            let key: &objc2_core_foundation::CFString = kCVPixelBufferPixelFormatTypeKey;
            // CFString and NSString are the same object, bridged.
            &*(&raw const *key).cast::<NSString>()
        };
        let format = NSNumber::new_u32(PICTURES);
        let format: &AnyObject = format.as_ref();
        let settings = NSDictionary::from_slices(&[key], &[format]);
        output.setVideoSettings(Some(&settings));
        output.setAlwaysDiscardsLateVideoFrames(true);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        if !session.canAddOutput(&output) {
            return Err(refused("camera output"));
        }
        session.addOutput(&output);
        let connection = AVMediaTypeVideo
            .and_then(|video| output.connectionWithMediaType(video))
            .ok_or_else(|| refused("camera connection"))?;
        // What is sent is never a mirror; the self-view flips itself.
        if connection.isVideoMirroringSupported() {
            connection.setAutomaticallyAdjustsVideoMirroring(false);
            connection.setVideoMirrored(false);
        }
        session.commitConfiguration();
        (session, output, connection)
    };

    let mut camera = AvCamera {
        session,
        output,
        connection,
        _delegate: delegate,
        _queue: queue,
        slot,
        rang,
        name: if front { FRONT } else { BACK },
        size,
        heights,
        orientation: 0,
        opened: Instant::now(),
        pace: Pace::default(),
        spare: None,
    };
    camera.follow_the_screen();
    // SAFETY: a configured session; the call returns once it runs, or
    // has failed to, and then no picture comes and `next` says so.
    unsafe { camera.session.startRunning() };
    info!("camera: {}, {}x{}", camera.name, size.0, size.1);
    Ok(camera)
}

impl AvCamera {
    /// Tells the connection which way up the screen is, when it changed.
    #[expect(
        deprecated,
        reason = "by orientation iOS knows how each camera is mounted; by angle, its successor, the app has to"
    )]
    fn follow_the_screen(&mut self) {
        use objc2_av_foundation::AVCaptureVideoOrientation;

        let screen = SCREEN.load(Ordering::Relaxed);
        if screen == self.orientation {
            return;
        }
        self.orientation = screen;
        // SAFETY: asked first, as AVFoundation wants; the value is one of
        // the four it names (`set_interface_orientation`).
        unsafe {
            if self.connection.isVideoOrientationSupported() {
                self.connection
                    .setVideoOrientation(AVCaptureVideoOrientation(screen));
            }
        }
    }

    /// The next picture the rate lets through, waited for.
    fn next(&mut self) -> Result<Sample, CameraError> {
        loop {
            self.follow_the_screen();
            match self.rang.recv_timeout(SILENT) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(CameraError::Backend(format!("no picture for {SILENT:?}")));
                }
                // The slot holds a sender: not while we do.
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(CameraError::Backend("the camera closed".into()));
                }
            }
            let newest = self.slot.newest.lock().ok().and_then(|mut n| n.take());
            if let Some(sample) = newest
                && self.pace.take(Instant::now())
            {
                return Ok(sample);
            }
        }
    }
}

/// The colours of a picture. HD ones say BT.709, which is the encoder's
/// own; the small ones BT.601.
fn color_of(image: &CVPixelBuffer) -> ColorSpec {
    // SAFETY: immutable constants of CoreVideo, and a valid buffer; the
    // mode is not asked for.
    let is_601 = unsafe {
        image
            .attachment(kCVImageBufferYCbCrMatrixKey, ptr::null_mut())
            .is_some_and(|matrix| {
                let of_601: &CFType = kCVImageBufferYCbCrMatrix_ITU_R_601_4;
                *matrix == *of_601
            })
    };
    ColorSpec {
        matrix: if is_601 { Matrix::Bt601 } else { Matrix::Bt709 },
        range: Range::Limited,
    }
}

/// The picture of `sample` as the encoder takes it, in `out`; its size.
fn copy_out(sample: &CMSampleBuffer, out: &mut Vec<u8>) -> Result<(u32, u32), CameraError> {
    let bad = |what: String| CameraError::Decode(what);
    // SAFETY: a valid sample buffer; the image is retained.
    let image = unsafe { sample.image_buffer() }.ok_or_else(|| bad("no picture".into()))?;
    let format = CVPixelBufferGetPixelFormatType(&image);
    if format != PICTURES || CVPixelBufferGetPlaneCount(&image) != 2 {
        return Err(bad(format!("pixel format {format:#x}")));
    }
    let side = |v: usize| u32::try_from(v).map_err(|_| bad(format!("a side of {v}")));
    let (width, height) = (
        side(CVPixelBufferGetWidth(&image))?,
        side(CVPixelBufferGetHeight(&image))?,
    );
    let color = color_of(&image);
    // SAFETY: a valid pixel buffer, unlocked below on every path.
    let locked = unsafe { CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) };
    if locked != 0 {
        return Err(bad(format!("lock: CVReturn {locked}")));
    }
    // A plane's bytes, and how long its rows are.
    let plane = |i: usize| {
        let stride = CVPixelBufferGetBytesPerRowOfPlane(&image, i);
        let rows = CVPixelBufferGetHeightOfPlane(&image, i);
        let base = CVPixelBufferGetBaseAddressOfPlane(&image, i);
        if base.is_null() {
            return (&[][..], stride);
        }
        // SAFETY: while locked, `base` points at `rows` rows of `stride`
        // bytes. The slice is read before the unlock below and kept by
        // nobody.
        let bytes = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), stride * rows) };
        (bytes, stride)
    };
    let ((y, y_stride), (uv, c_stride)) = (plane(0), plane(1));
    let converted = nv12::from_camera(
        &CameraPlanes {
            y,
            y_stride,
            u: uv,
            v: uv.get(1..).unwrap_or_default(),
            c_stride,
            c_step: 2,
            width,
            height,
            color,
        },
        // iOS has turned it.
        Turn::None,
        &mut Vec::new(),
        out,
    );
    // SAFETY: locked above, with the same flags.
    let unlocked =
        unsafe { CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) };
    if unlocked != 0 {
        warn!("camera: unlock: CVReturn {unlocked}");
    }
    converted.map_err(bad)
}

impl Camera for AvCamera {
    fn frame(&mut self) -> Result<Frame, CameraError> {
        let mut data = self.spare.take().unwrap_or_default();
        // The camera thread is ours, not a run loop's: nobody else drains
        // what AVFoundation autoreleases on it.
        let (width, height) = autoreleasepool(|_| {
            let sample = self.next()?;
            copy_out(&sample.0, &mut data)
        })?;
        Ok(Frame {
            data,
            width,
            height,
            timestamp_ms: u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX),
            format: PixelFormat::Nv12,
        })
    }

    fn skip(&mut self) -> Result<(), CameraError> {
        autoreleasepool(|_| self.next().map(drop))
    }

    fn recycle(&mut self, data: Vec<u8>) {
        self.spare = Some(data);
    }

    fn size(&self) -> (u32, u32) {
        // 3 and 4 are the sideways ones.
        if self.orientation >= 3 {
            self.size
        } else {
            (self.size.1, self.size.0)
        }
    }

    fn name(&self) -> &str {
        self.name
    }

    fn heights(&mut self) -> Vec<u32> {
        self.heights.clone()
    }

    fn mode(&self) -> String {
        format!("{}x{} {PHONE_FPS} fps NV12", self.size.0, self.size.1)
    }
}
