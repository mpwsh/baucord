//! Android's cameras through the NDK's Camera2 (`libcamera2ndk`, there
//! since API 24): the phone's own camera as a [`Camera`].
//!
//! The `ndk` crate binds the image reader the pictures come out of, but
//! not the camera API itself, so the few functions used are declared
//! here, as `camera/NdkCamera*.h` has them.
//!
//! Shape: one repeating request into an `AImageReader`. Its listener,
//! on a thread of the system's, only rings a bell; [`Camera::frame`]
//! waits for it on the camera thread, takes the newest picture, and
//! turns it upright (`crate::upright`). While no camera is open nothing
//! of this runs: no thread, no timer.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use log::{info, warn};
use ndk::media::image_reader::{AcquireResult, Image, ImageFormat, ImageReader};
use ndk::native_window::NativeWindow;

use crate::camera::{Camera, CameraError, CameraInfo, BACK, FRONT};
use crate::upright::{self, Pace, Turn, PHONE_FPS};
use crate::yuv::{self, ColorSpec, Matrix, Plane, Range, Yuv420Layout};
use crate::{Frame, PixelFormat};

/// How long the camera may say nothing before it is taken as gone. The
/// first picture of a cold camera takes about a second.
const SILENT: Duration = Duration::from_secs(5);
/// Pictures the reader holds: one being read, one waiting, one being
/// written.
const READER_IMAGES: i32 = 3;
/// What Camera2 hands out as `YUV_420_888`: JFIF, so BT.601 over the
/// whole range.
const CAMERA_COLOR: ColorSpec = ColorSpec {
    matrix: Matrix::Bt601,
    range: Range::Full,
};

/// How far the screen is turned from the phone's natural way up, in
/// degrees. The host says ([`set_display_rotation`]).
static DISPLAY_ROTATION: AtomicI32 = AtomicI32::new(0);

/// The screen was turned: 0, 90, 180 or 270. An open camera follows
/// from its next picture.
pub fn set_display_rotation(degrees: i32) {
    DISPLAY_ROTATION.store(degrees, Ordering::Relaxed);
}

// ── The NDK ─────────────────────────────────────────────────────────────

mod ffi {
    use super::{c_char, c_int, c_void};

    macro_rules! opaque {
        ($($name:ident),* $(,)?) => {
            $(#[repr(C)] pub struct $name { _private: [u8; 0] })*
        };
    }
    opaque!(
        ACameraManager,
        ACameraMetadata,
        ACameraDevice,
        ACameraCaptureSession,
        ACaptureRequest,
        ACameraOutputTarget,
        ACaptureSessionOutput,
        ACaptureSessionOutputContainer,
        ANativeWindow,
    );

    pub type Status = c_int;
    pub const OK: Status = 0;
    pub const ERROR_CAMERA_DISABLED: Status = -10_012;
    pub const ERROR_PERMISSION_DENIED: Status = -10_013;

    pub const TEMPLATE_RECORD: c_int = 3;

    // `NdkCameraMetadataTags.h`: a section's number shifted by 16, plus
    // the tag's place in it.
    pub const CONTROL_AE_TARGET_FPS_RANGE: u32 = (1 << 16) + 5;
    pub const CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES: u32 = (1 << 16) + 20;
    pub const LENS_FACING: u32 = (8 << 16) + 5;
    pub const SCALER_AVAILABLE_STREAM_CONFIGURATIONS: u32 = (13 << 16) + 10;
    pub const SENSOR_ORIENTATION: u32 = (14 << 16) + 14;

    pub const LENS_FACING_FRONT: u8 = 0;
    pub const LENS_FACING_BACK: u8 = 1;
    /// `AIMAGE_FORMAT_YUV_420_888`, as the stream configurations say it.
    pub const YUV_420_888: i32 = 0x23;
    pub const STREAM_OUTPUT: i32 = 0;

    #[repr(C)]
    pub struct ACameraIdList {
        pub num_cameras: c_int,
        pub camera_ids: *const *const c_char,
    }

    #[repr(C)]
    pub union MetadataData {
        pub u8: *const u8,
        pub i32: *const i32,
    }

    #[repr(C)]
    pub struct ACameraMetadataConstEntry {
        pub tag: u32,
        pub kind: u8,
        pub count: u32,
        pub data: MetadataData,
    }

    #[repr(C)]
    pub struct ACameraDeviceStateCallbacks {
        pub context: *mut c_void,
        pub on_disconnected: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraDevice)>,
        pub on_error: Option<unsafe extern "C" fn(*mut c_void, *mut ACameraDevice, c_int)>,
    }

    type SessionState = Option<unsafe extern "C" fn(*mut c_void, *mut ACameraCaptureSession)>;

    #[repr(C)]
    pub struct ACameraCaptureSessionStateCallbacks {
        pub context: *mut c_void,
        pub on_closed: SessionState,
        pub on_ready: SessionState,
        pub on_active: SessionState,
    }

    #[link(name = "camera2ndk")]
    unsafe extern "C" {
        pub fn ACameraManager_create() -> *mut ACameraManager;
        pub fn ACameraManager_delete(manager: *mut ACameraManager);
        pub fn ACameraManager_getCameraIdList(
            manager: *mut ACameraManager,
            list: *mut *mut ACameraIdList,
        ) -> Status;
        pub fn ACameraManager_deleteCameraIdList(list: *mut ACameraIdList);
        pub fn ACameraManager_getCameraCharacteristics(
            manager: *mut ACameraManager,
            id: *const c_char,
            out: *mut *mut ACameraMetadata,
        ) -> Status;
        pub fn ACameraManager_openCamera(
            manager: *mut ACameraManager,
            id: *const c_char,
            callbacks: *mut ACameraDeviceStateCallbacks,
            device: *mut *mut ACameraDevice,
        ) -> Status;

        pub fn ACameraMetadata_getConstEntry(
            metadata: *const ACameraMetadata,
            tag: u32,
            entry: *mut ACameraMetadataConstEntry,
        ) -> Status;
        pub fn ACameraMetadata_free(metadata: *mut ACameraMetadata);

        pub fn ACameraDevice_close(device: *mut ACameraDevice) -> Status;
        pub fn ACameraDevice_createCaptureRequest(
            device: *const ACameraDevice,
            template: c_int,
            request: *mut *mut ACaptureRequest,
        ) -> Status;
        pub fn ACameraDevice_createCaptureSession(
            device: *mut ACameraDevice,
            outputs: *const ACaptureSessionOutputContainer,
            callbacks: *const ACameraCaptureSessionStateCallbacks,
            session: *mut *mut ACameraCaptureSession,
        ) -> Status;

        pub fn ACaptureSessionOutputContainer_create(
            container: *mut *mut ACaptureSessionOutputContainer,
        ) -> Status;
        pub fn ACaptureSessionOutputContainer_free(container: *mut ACaptureSessionOutputContainer);
        pub fn ACaptureSessionOutputContainer_add(
            container: *mut ACaptureSessionOutputContainer,
            output: *const ACaptureSessionOutput,
        ) -> Status;
        pub fn ACaptureSessionOutput_create(
            window: *mut ANativeWindow,
            output: *mut *mut ACaptureSessionOutput,
        ) -> Status;
        pub fn ACaptureSessionOutput_free(output: *mut ACaptureSessionOutput);

        pub fn ACameraOutputTarget_create(
            window: *mut ANativeWindow,
            output: *mut *mut ACameraOutputTarget,
        ) -> Status;
        pub fn ACameraOutputTarget_free(output: *mut ACameraOutputTarget);
        pub fn ACaptureRequest_addTarget(
            request: *mut ACaptureRequest,
            output: *const ACameraOutputTarget,
        ) -> Status;
        pub fn ACaptureRequest_setEntry_i32(
            request: *mut ACaptureRequest,
            tag: u32,
            count: u32,
            data: *const i32,
        ) -> Status;
        pub fn ACaptureRequest_free(request: *mut ACaptureRequest);

        pub fn ACameraCaptureSession_setRepeatingRequest(
            session: *mut ACameraCaptureSession,
            callbacks: *mut c_void,
            count: c_int,
            requests: *mut *mut ACaptureRequest,
            sequence_id: *mut c_int,
        ) -> Status;
        pub fn ACameraCaptureSession_close(session: *mut ACameraCaptureSession);
    }
}

/// A status as a result, saying what was being done.
fn check(status: ffi::Status, what: &str) -> Result<(), CameraError> {
    match status {
        ffi::OK => Ok(()),
        ffi::ERROR_PERMISSION_DENIED | ffi::ERROR_CAMERA_DISABLED => Err(CameraError::NotAllowed),
        _ => Err(CameraError::Backend(format!("{what}: status {status}"))),
    }
}

/// One of the NDK's objects, freed with its own function when dropped.
struct Owned<T> {
    ptr: *mut T,
    free: unsafe extern "C" fn(*mut T),
}

impl<T> Owned<T> {
    /// What `make` writes through the pointer it is given.
    fn make(
        what: &str,
        free: unsafe extern "C" fn(*mut T),
        make: impl FnOnce(*mut *mut T) -> ffi::Status,
    ) -> Result<Self, CameraError> {
        let mut ptr = null_mut();
        check(make(&raw mut ptr), what)?;
        if ptr.is_null() {
            return Err(CameraError::Backend(format!("{what}: nothing came back")));
        }
        Ok(Self { ptr, free })
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from the NDK call this `free` is the pair
        // of (`make`'s callers), is not null, and is freed only here.
        unsafe { (self.free)(self.ptr) }
    }
}

unsafe extern "C" fn close_device(device: *mut ffi::ACameraDevice) {
    // SAFETY: called by `Owned` with the device it owns, once.
    let status = unsafe { ffi::ACameraDevice_close(device) };
    if status != ffi::OK {
        warn!("camera: closing it answered {status}");
    }
}

// ── What cameras there are ──────────────────────────────────────────────

/// A camera's facts, as its characteristics give them.
#[derive(Debug, Clone)]
struct Lens {
    id: CString,
    front: bool,
    /// How far its sensor is turned from the phone's natural way up.
    sensor: i32,
    sizes: Vec<(u32, u32)>,
    rates: Vec<(i32, i32)>,
}

impl Lens {
    const fn name(&self) -> &'static str {
        if self.front {
            FRONT
        } else {
            BACK
        }
    }

    /// The short sides it offers, tallest first: what a height is to a
    /// webcam, however the phone is held.
    fn heights(&self) -> Vec<u32> {
        let mut heights: Vec<u32> = self.sizes.iter().map(|&(w, h)| w.min(h)).collect();
        heights.sort_unstable_by(|a, b| b.cmp(a));
        heights.dedup();
        heights
    }
}

type Manager = Owned<ffi::ACameraManager>;

fn manager() -> Result<Manager, CameraError> {
    // SAFETY: no preconditions; the answer is checked for null.
    let ptr = unsafe { ffi::ACameraManager_create() };
    if ptr.is_null() {
        return Err(CameraError::Backend("no camera manager".into()));
    }
    Ok(Owned {
        ptr,
        free: ffi::ACameraManager_delete,
    })
}

/// The values under `tag`, or nothing.
fn entry<T>(
    metadata: &Owned<ffi::ACameraMetadata>,
    tag: u32,
    data: impl FnOnce(&ffi::MetadataData) -> *const T,
) -> &[T] {
    let mut entry = ffi::ACameraMetadataConstEntry {
        tag: 0,
        kind: 0,
        count: 0,
        data: ffi::MetadataData { u8: null() },
    };
    // SAFETY: the metadata is alive (borrowed), `entry` is ours to fill.
    let status = unsafe { ffi::ACameraMetadata_getConstEntry(metadata.ptr, tag, &raw mut entry) };
    let values = data(&entry.data);
    if status != ffi::OK || values.is_null() {
        return &[];
    }
    // SAFETY: the NDK gives `count` values of the tag's own type (the
    // caller reads the type `NdkCameraMetadataTags.h` names), in memory
    // the metadata owns: they live as long as its borrow.
    unsafe { std::slice::from_raw_parts(values, entry.count as usize) }
}

/// The front and the back camera, the first of each, front first: the
/// one a call starts with. A phone's other lenses are the back camera's
/// own business.
fn lenses(manager: &Manager) -> Result<Vec<Lens>, CameraError> {
    // SAFETY: the manager is alive, `out` is written before it is read,
    // and the list is freed by `Owned`.
    let list = Owned::make(
        "the camera list",
        ffi::ACameraManager_deleteCameraIdList,
        |out| unsafe { ffi::ACameraManager_getCameraIdList(manager.ptr, out) },
    )?;
    // SAFETY: the list the call above made, as long as it says, alive
    // until the end of this function.
    let ids = unsafe {
        let list = &*list.ptr;
        if list.camera_ids.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(
                list.camera_ids,
                usize::try_from(list.num_cameras).unwrap_or(0),
            )
        }
    };
    let mut found: Vec<Lens> = Vec::new();
    for &id in ids {
        // SAFETY: the list holds C strings, alive until it is freed.
        let id = unsafe { CStr::from_ptr(id) }.to_owned();
        let facts = Owned::make(
            "a camera's characteristics",
            ffi::ACameraMetadata_free,
            |out| {
                // SAFETY: as above.
                unsafe {
                    ffi::ACameraManager_getCameraCharacteristics(manager.ptr, id.as_ptr(), out)
                }
            },
        );
        let Ok(facts) = facts else {
            continue;
        };
        // SAFETY: a byte tag in the NDK's header.
        let facing = entry(&facts, ffi::LENS_FACING, |d| unsafe { d.u8 });
        let front = match facing.first() {
            Some(&ffi::LENS_FACING_FRONT) => true,
            Some(&ffi::LENS_FACING_BACK) => false,
            _ => continue,
        };
        if found.iter().any(|l| l.front == front) {
            continue;
        }
        // SAFETY: an int32 tag in the NDK's header.
        let sensor = entry(&facts, ffi::SENSOR_ORIENTATION, |d| unsafe { d.i32 });
        // SAFETY: an int32 tag in the NDK's header.
        let streams = entry(
            &facts,
            ffi::SCALER_AVAILABLE_STREAM_CONFIGURATIONS,
            |d| unsafe { d.i32 },
        );
        // SAFETY: an int32 tag in the NDK's header.
        let rates = entry(
            &facts,
            ffi::CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES,
            |d| unsafe { d.i32 },
        );
        found.push(Lens {
            front,
            sensor: sensor
                .first()
                .copied()
                .unwrap_or(if front { 270 } else { 90 }),
            sizes: streams
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|s| s[0] == ffi::YUV_420_888 && s[3] == ffi::STREAM_OUTPUT)
                .filter_map(|s| Some((u32::try_from(s[1]).ok()?, u32::try_from(s[2]).ok()?)))
                .collect(),
            rates: rates
                .as_chunks::<2>()
                .0
                .iter()
                .map(|r| (r[0], r[1]))
                .collect(),
            id,
        });
    }
    found.sort_by_key(|l| !l.front);
    Ok(found)
}

pub fn list() -> Result<Vec<CameraInfo>, CameraError> {
    Ok((0u32..)
        .zip(lenses(&manager()?)?)
        .map(|(index, lens)| CameraInfo {
            index,
            name: lens.name().to_string(),
        })
        .collect())
}

fn lens_at(manager: &Manager, index: u32) -> Result<Lens, CameraError> {
    lenses(manager)?
        .into_iter()
        .nth(index as usize)
        .ok_or(CameraError::NoCamera)
}

/// The heights camera `index` can deliver, tallest first.
pub fn heights(index: u32) -> Result<Vec<u32>, CameraError> {
    Ok(lens_at(&manager()?, index)?.heights())
}

// ── An open camera ──────────────────────────────────────────────────────

/// What the system's callbacks reach: they ring, the camera thread
/// looks.
struct Bell {
    ring: SyncSender<()>,
    /// Taken away (another app, the policy) or broken.
    lost: AtomicBool,
}

impl Bell {
    /// # Safety
    /// `context` is a `Bell` that outlives the device: `Camera2::bell`.
    unsafe fn lose(context: *mut c_void, why: &str) {
        // SAFETY: the caller's promise.
        let bell = unsafe { &*context.cast::<Self>() };
        warn!("camera: {why}");
        bell.lost.store(true, Ordering::Relaxed);
        let _ = bell.ring.try_send(());
    }
}

unsafe extern "C" fn on_disconnected(context: *mut c_void, _: *mut ffi::ACameraDevice) {
    // SAFETY: `Camera2::bell`, registered with the device.
    unsafe { Bell::lose(context, "taken by another app or the system") }
}

unsafe extern "C" fn on_error(context: *mut c_void, _: *mut ffi::ACameraDevice, error: c_int) {
    // SAFETY: as above.
    unsafe { Bell::lose(context, &format!("device error {error}")) }
}

unsafe extern "C" fn on_session_state(_: *mut c_void, _: *mut ffi::ACameraCaptureSession) {}

/// An open camera. The fields drop in the order they are written: the
/// session before the device that made it, the device (whose close
/// waits for its callbacks to end) before what the callbacks and the
/// pictures use.
pub struct Camera2 {
    _session: Owned<ffi::ACameraCaptureSession>,
    _request: Owned<ffi::ACaptureRequest>,
    _target: Owned<ffi::ACameraOutputTarget>,
    _outputs: Owned<ffi::ACaptureSessionOutputContainer>,
    _output: Owned<ffi::ACaptureSessionOutput>,
    _device: Owned<ffi::ACameraDevice>,
    _manager: Manager,
    /// Behind a pointer the device holds: never moved, never replaced.
    bell: Box<Bell>,
    rang: Receiver<()>,
    _window: NativeWindow,
    reader: ImageReader,
    lens: Lens,
    size: (u32, u32),
    rate: Option<(i32, i32)>,
    opened: Instant,
    pace: Pace,
    /// Reused from picture to picture.
    planes: Vec<u8>,
    sideways: Vec<u8>,
    spare: Option<Vec<u8>>,
}

/// Camera `index`, at the smallest size whose short side is `short`.
pub fn open(index: u32, short: u32) -> Result<Camera2, CameraError> {
    let manager = manager()?;
    let lens = lens_at(&manager, index)?;
    let size = upright::pick_size(&lens.sizes, short).ok_or(CameraError::NoCamera)?;
    let rate = upright::pick_rate(&lens.rates);

    let (ring, rang) = sync_channel(1);
    let media =
        |what: &str, e: ndk::media_error::MediaError| CameraError::Backend(format!("{what}: {e}"));
    let mut reader = ImageReader::new(
        size.0 as i32,
        size.1 as i32,
        ImageFormat::YUV_420_888,
        READER_IMAGES,
    )
    .map_err(|e| media("image reader", e))?;
    let on_image = ring.clone();
    reader
        .set_image_listener(Box::new(move |_| {
            // Full: the camera thread has yet to take the last ring.
            let _ = on_image.try_send(());
        }))
        .map_err(|e| media("image listener", e))?;
    let window = reader.window().map_err(|e| media("image window", e))?;
    let raw_window = window.ptr().as_ptr().cast::<ffi::ANativeWindow>();

    let bell = Box::new(Bell {
        ring,
        lost: AtomicBool::new(false),
    });
    let mut callbacks = ffi::ACameraDeviceStateCallbacks {
        context: (&raw const *bell).cast_mut().cast(),
        on_disconnected: Some(on_disconnected),
        on_error: Some(on_error),
    };
    // Of every call below: each pointer passed is an object made above it
    // and still owned here, or a place on this stack the call writes. The
    // NDK copies the callback structs. `bell` outlives the device, by
    // `Camera2`'s field order, and here by the reverse order of
    // declaration on an early return.
    // SAFETY: live pointers, as said above.
    let device = Owned::make("open", close_device, |out| unsafe {
        ffi::ACameraManager_openCamera(manager.ptr, lens.id.as_ptr(), &raw mut callbacks, out)
    })?;
    // SAFETY: live pointers, as said above.
    let output = Owned::make(
        "session output",
        ffi::ACaptureSessionOutput_free,
        |out| unsafe { ffi::ACaptureSessionOutput_create(raw_window, out) },
    )?;
    // SAFETY: live pointers, as said above.
    let outputs = Owned::make(
        "session outputs",
        ffi::ACaptureSessionOutputContainer_free,
        |out| unsafe { ffi::ACaptureSessionOutputContainer_create(out) },
    )?;
    check(
        // SAFETY: live pointers, as said above.
        unsafe { ffi::ACaptureSessionOutputContainer_add(outputs.ptr, output.ptr) },
        "session outputs",
    )?;
    // SAFETY: live pointers, as said above.
    let target = Owned::make(
        "output target",
        ffi::ACameraOutputTarget_free,
        |out| unsafe { ffi::ACameraOutputTarget_create(raw_window, out) },
    )?;
    // SAFETY: live pointers, as said above.
    let request = Owned::make("request", ffi::ACaptureRequest_free, |out| unsafe {
        ffi::ACameraDevice_createCaptureRequest(device.ptr, ffi::TEMPLATE_RECORD, out)
    })?;
    check(
        // SAFETY: live pointers, as said above.
        unsafe { ffi::ACaptureRequest_addTarget(request.ptr, target.ptr) },
        "request target",
    )?;
    if let Some((least, most)) = rate {
        let range = [least, most];
        // SAFETY: live pointers, as said above.
        let status = unsafe {
            ffi::ACaptureRequest_setEntry_i32(
                request.ptr,
                ffi::CONTROL_AE_TARGET_FPS_RANGE,
                2,
                range.as_ptr(),
            )
        };
        if status != ffi::OK {
            info!("camera: its own rate, it did not take {least}-{most} fps ({status})");
        }
    }
    let states = ffi::ACameraCaptureSessionStateCallbacks {
        context: null_mut(),
        on_closed: Some(on_session_state),
        on_ready: Some(on_session_state),
        on_active: Some(on_session_state),
    };
    // SAFETY: live pointers, as said above.
    let session = Owned::make("session", ffi::ACameraCaptureSession_close, |out| unsafe {
        ffi::ACameraDevice_createCaptureSession(device.ptr, outputs.ptr, &raw const states, out)
    })?;
    let mut requests = [request.ptr];
    check(
        // SAFETY: live pointers, as said above.
        unsafe {
            ffi::ACameraCaptureSession_setRepeatingRequest(
                session.ptr,
                null_mut(),
                1,
                requests.as_mut_ptr(),
                null_mut(),
            )
        },
        "start",
    )?;
    info!(
        "camera: {} ({:?}), {}x{}, sensor at {}°, {rate:?} fps",
        lens.name(),
        lens.id,
        size.0,
        size.1,
        lens.sensor
    );
    Ok(Camera2 {
        _session: session,
        _request: request,
        _target: target,
        _outputs: outputs,
        _output: output,
        _device: device,
        _manager: manager,
        bell,
        rang,
        _window: window,
        reader,
        lens,
        size,
        rate,
        opened: Instant::now(),
        pace: Pace::default(),
        planes: Vec::new(),
        sideways: Vec::new(),
        spare: None,
    })
}

/// The image's three planes, one after the other in `planes`, and where
/// they are.
fn gather(image: &Image, planes: &mut Vec<u8>) -> Result<Yuv420Layout, CameraError> {
    let bad = |e: ndk::media_error::MediaError| CameraError::Decode(e.to_string());
    let side = |v: i32| {
        u32::try_from(v).map_err(|_| CameraError::Decode(format!("a side or stride of {v}")))
    };
    planes.clear();
    let mut plane = |i: i32| -> Result<Plane, CameraError> {
        let offset = planes.len();
        planes.extend_from_slice(image.plane_data(i).map_err(bad)?);
        Ok(Plane {
            offset,
            row_stride: side(image.plane_row_stride(i).map_err(bad)?)? as usize,
            pixel_stride: side(image.plane_pixel_stride(i).map_err(bad)?)? as usize,
        })
    };
    Ok(Yuv420Layout {
        y: plane(0)?,
        u: plane(1)?,
        v: plane(2)?,
        crop_x: 0,
        crop_y: 0,
        width: side(image.width().map_err(bad)?)?,
        height: side(image.height().map_err(bad)?)?,
        step: 1,
    })
}

impl Camera2 {
    /// How the picture turns to be upright on the screen as it is now.
    fn turn(&self) -> Turn {
        Turn::for_camera(
            self.lens.sensor,
            DISPLAY_ROTATION.load(Ordering::Relaxed),
            self.lens.front,
        )
    }

    /// The next picture the rate lets through, waited for.
    fn next(&mut self) -> Result<Image, CameraError> {
        loop {
            match self.rang.recv_timeout(SILENT) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(CameraError::Backend(format!("no picture for {SILENT:?}")));
                }
                // The bell holds a sender: not while we do.
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(CameraError::Backend("the camera closed".into()));
                }
            }
            if self.bell.lost.load(Ordering::Relaxed) {
                return Err(CameraError::Backend("the camera was taken away".into()));
            }
            match self.reader.acquire_latest_image() {
                Ok(AcquireResult::Image(image)) => {
                    if self.pace.take(Instant::now()) {
                        return Ok(image);
                    }
                }
                Ok(AcquireResult::NoBufferAvailable | AcquireResult::MaxImagesAcquired) => {}
                Err(e) => return Err(CameraError::Backend(format!("image reader: {e}"))),
            }
        }
    }
}

impl Camera for Camera2 {
    fn frame(&mut self) -> Result<Frame, CameraError> {
        let image = self.next()?;
        let layout = gather(&image, &mut self.planes)?;
        // The reader wants it back before the conversion.
        drop(image);
        let turn = self.turn();
        let mut data = self.spare.take().unwrap_or_default();
        let bytes = layout.width as usize * layout.height as usize * 4;
        let convert = |out: &mut Vec<u8>| {
            out.resize(bytes, 0);
            yuv::to_rgba_into(&self.planes, &layout, CAMERA_COLOR, out, None)
        };
        if turn == Turn::None {
            convert(&mut data)
        } else {
            convert(&mut self.sideways)
                .and_then(|()| upright::turn_into(&self.sideways, layout.width, turn, &mut data))
        }
        .map_err(CameraError::Decode)?;
        let (width, height) = turn.size(layout.width, layout.height);
        Ok(Frame {
            data,
            width,
            height,
            timestamp_ms: u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX),
            format: PixelFormat::Rgba,
        })
    }

    fn skip(&mut self) -> Result<(), CameraError> {
        self.next().map(drop)
    }

    fn recycle(&mut self, data: Vec<u8>) {
        self.spare = Some(data);
    }

    fn size(&self) -> (u32, u32) {
        self.turn().size(self.size.0, self.size.1)
    }

    fn name(&self) -> &str {
        self.lens.name()
    }

    fn heights(&mut self) -> Vec<u32> {
        self.lens.heights()
    }

    fn mode(&self) -> String {
        let (w, h) = self.size;
        format!(
            "{w}x{h} {} fps YUV_420_888",
            self.rate.map_or(PHONE_FPS as i32, |(_, most)| most)
        )
    }
}
