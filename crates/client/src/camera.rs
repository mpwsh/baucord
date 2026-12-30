//! Our camera (1.5): capture → encode → the network thread, on a thread
//! of its own.
//!
//! Started and stopped by the UI ([`CameraControl`]); idle, the thread
//! sleeps on its control channel. Running, it is paced by the camera:
//! each [`video::camera::Camera::frame`] waits for the device's next
//! picture, which is encoded as H.264 (the share's encoder, at the
//! size Settings → Camera asks — 720p by default — or the camera's own
//! when smaller) and handed to the network thread as
//! [`MediaOut::CameraFrame`] for the camera's own uplink track. A
//! viewer's keyframe request forces the next frame to be one; the
//! relay's `CameraHealth` steps the picture down a size at a time
//! while viewers lose — never below [`Quality::CAMERA_FLOOR`] — and
//! back up once they have not for a while.
//!
//! The device belongs to this thread (some backends cannot move
//! between threads), so it is opened here, not handed in.
//!
//! The self-view: while something on screen shows it
//! ([`CameraShared::set_preview_wanted`]), a smaller copy of every
//! frame — the rate the others see us at — goes into [`CameraShared`],
//! newest only, and the UI is woken to take it. Settings → Camera's
//! preview is the same thread without the encoder
//! (`Start { send: false }`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender, TryRecvError};
use log::{debug, info, warn};
pub use video::camera::{BACK, FRONT};
use video::{EncoderPreference, Quality, VideoEncoder};

use crate::network::MediaOut;
use crate::WakeFn;

/// The screen was turned: an open camera follows, so that its picture
/// stays upright. In the system's own terms: Android's degrees
/// (`Display.getRotation` × 90), iOS's `UIInterfaceOrientation`.
#[cfg(target_os = "android")]
pub fn set_screen_turn(degrees: i32) {
    video::camera2::set_display_rotation(degrees);
}
#[cfg(target_os = "ios")]
pub use video::avcapture::{ask_access, set_interface_orientation as set_screen_turn};

/// What the UI tells the camera thread.
#[derive(Debug)]
pub enum CameraControl {
    /// Open a camera — `device` by its name, the first one when it is
    /// `None` or gone — and, with `send`, encode and send it; without,
    /// only the self-view runs (Settings → Camera's preview).
    Start {
        device: Option<String>,
        encoder: EncoderPreference,
        send: bool,
        /// The self-view reads as a mirror.
        mirror: bool,
        /// The size to send (`Quality::CAMERA`).
        quality: Quality,
    },
    /// The phone's other camera (Flip camera, 2.0): `device` in place of
    /// the open one, on the same track. The room hears nothing of it, the
    /// tile stays, and a keyframe follows.
    Switch {
        device: String,
        mirror: bool,
    },
    /// Close it.
    Stop,
    /// Settings → Camera changed what the open camera does.
    Options {
        mirror: bool,
        quality: Quality,
    },
    /// The cameras there are and the sizes one can deliver (Settings →
    /// Camera's lists): answered with [`CameraEvent::Cameras`], then
    /// [`CameraEvent::Heights`]. Listed here, not on the UI thread,
    /// where a slow driver held the window.
    Probe {
        device: Option<String>,
    },
    /// A viewer asked for a keyframe (`CameraKeyframeRequested`).
    ForceKeyframe,
    /// The relay's account of our camera's viewers (`CameraHealth`).
    Health {
        worst_loss: f32,
        viewers: u16,
    },
    Shutdown,
}

/// What the camera thread tells the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum CameraEvent {
    /// Frames are flowing at this size: time to tell the server. The
    /// rest is for the telemetry line (`TelemetryEvent::CameraStarted`).
    Started {
        width: u16,
        height: u16,
        camera: String,
        mode: String,
        encoder: String,
    },
    /// The camera closed (asked, or it failed after `Error`).
    Stopped,
    /// It could not start or stopped working.
    Error(CameraFailure),
    /// A `Probe`'s first answer: the cameras' names.
    Cameras(Vec<String>),
    /// A `Probe`'s answer: the camera's heights, tallest first (empty:
    /// it would not say, or there is none).
    Heights(Vec<u32>),
}

/// Why a camera did not start or stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraFailure {
    NoCamera,
    NotAllowed,
    Unsupported,
    NoEncoder,
    Other(String),
}

/// The camera to open: `device` by its name, else the first.
fn pick_camera(device: Option<&str>) -> Result<u32, CameraFailure> {
    let cameras = video::camera::list_cameras().map_err(|e| failure(&e))?;
    let first = cameras.first().ok_or(CameraFailure::NoCamera)?.index;
    Ok(device
        .and_then(|name| cameras.iter().find(|c| c.name == name))
        .map_or(first, |c| c.index))
}

/// The newest self-view picture: RGBA, its width and height.
pub type Preview = (Vec<u8>, u32, u32);

/// Between the thread and the UI: the self-view.
///
/// One picture waits at most, the newest. Its buffer goes round: the
/// UI hands it back once the picture is on screen ([`Self::recycle`]),
/// and a picture the UI never took is written over, so a self-view at
/// the camera's rate allocates nothing once it runs.
#[derive(Default)]
pub struct CameraShared {
    preview: Mutex<Option<Preview>>,
    /// A buffer the UI is done with, for the next picture.
    spare: Mutex<Option<Vec<u8>>>,
    wanted: AtomicBool,
    /// How many lines its picture needs ([`Self::set_preview_lines`]).
    lines: AtomicU32,
}

impl CameraShared {
    /// Whether anything on screen shows the self-view (our tile in
    /// Channel view, Settings → Camera's preview). While nothing does,
    /// the thread makes no picture for it and wakes nobody: the UI was
    /// woken for every one, in the tray and behind Settings too.
    pub fn set_preview_wanted(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::Relaxed);
    }

    /// The self-view is drawn as large as everyone's tile: its short
    /// side keeps this many lines, as theirs do
    /// (`ScreenControl::CameraLines`).
    pub fn set_preview_lines(&self, lines: u32) {
        self.lines.store(lines, Ordering::Relaxed);
    }

    #[must_use]
    pub fn preview_wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    /// The newest self-view picture, if one came since the last take.
    #[must_use]
    pub fn take_preview(&self) -> Option<Preview> {
        self.preview.lock().ok()?.take()
    }

    /// Whether a self-view picture waits to be taken.
    #[must_use]
    pub fn preview_waits(&self) -> bool {
        self.preview.lock().is_ok_and(|p| p.is_some())
    }

    /// A taken picture's buffer, back for the next one.
    pub fn recycle(&self, pixels: Vec<u8>) {
        if let Ok(mut spare) = self.spare.lock() {
            *spare = Some(pixels);
        }
    }

    /// The buffer to write the next picture into: the waiting
    /// picture's when the UI has not taken it (it is replaced), else
    /// the one the UI gave back, else a new one.
    fn next_buffer(&self) -> Vec<u8> {
        if let Some((pixels, ..)) = self.take_preview() {
            return pixels;
        }
        self.spare
            .lock()
            .ok()
            .and_then(|mut spare| spare.take())
            .unwrap_or_default()
    }

    fn put(&self, picture: Preview) {
        if let Ok(mut preview) = self.preview.lock() {
            *preview = Some(picture);
        }
    }

    /// The camera closed: no picture waits, no buffer is kept.
    fn clear(&self) {
        let _ = self.take_preview();
        if let Ok(mut spare) = self.spare.lock() {
            *spare = None;
        }
    }
}

pub struct CameraThreadHandle {
    pub tx: Sender<CameraControl>,
    pub event_rx: Receiver<CameraEvent>,
    pub shared: Arc<CameraShared>,
}

impl CameraThreadHandle {
    /// Start the thread; it sleeps until the first `Start`.
    #[must_use]
    pub fn spawn(media_tx: Sender<MediaOut>, wake: WakeFn) -> Self {
        let (tx, rx) = unbounded();
        let (event_tx, event_rx) = unbounded();
        let shared = Arc::new(CameraShared::default());
        let thread_shared = Arc::clone(&shared);
        let _ = thread::Builder::new()
            .name("camera".into())
            .spawn(move || run(&rx, &event_tx, &media_tx, &thread_shared, &wake));
        Self {
            tx,
            event_rx,
            shared,
        }
    }
}

/// Health reports (one a second) in a row with loss before stepping
/// down, and without before stepping back up.
const LOSSY_REPORTS_DOWN: u32 = 3;
const CLEAN_REPORTS_UP: u32 = 15;
/// What counts as loss in a report: a viewer behind on a twentieth.
const LOSSY: f32 = 0.05;
/// No sign of a viewer for this long (no `CameraHealth`, which comes
/// once a second while anyone watches, and no keyframe request): the
/// encoder rests. Viewers subscribe only while Channel view is on
/// their screen, so a call whose people are all in a game encoded 30
/// pictures a second and sent 1.7 Mbit/s for the relay to drop.
const UNWATCHED: Duration = Duration::from_secs(3);

/// Whether anyone watches our camera, from what the relay says.
#[derive(Debug, Clone, Copy)]
struct Audience {
    /// The last health report with viewers, keyframe request or start.
    heard: Instant,
    resting: bool,
}

impl Audience {
    fn new(now: Instant) -> Self {
        Self {
            heard: now,
            resting: false,
        }
    }

    /// A viewer was heard of. `true`: the encoder was resting and must
    /// begin again with a keyframe.
    fn heard(&mut self, now: Instant) -> bool {
        self.heard = now;
        std::mem::replace(&mut self.resting, false)
    }

    /// Whether this frame is encoded. Until the camera is announced
    /// it always is: the server learns of it from the first frame.
    fn encode(&mut self, now: Instant, announced: bool) -> bool {
        if announced && now.duration_since(self.heard) > UNWATCHED {
            self.resting = true;
        }
        !self.resting
    }
}

fn failure(e: &video::camera::CameraError) -> CameraFailure {
    use video::camera::CameraError as E;
    match e {
        E::NoCamera => CameraFailure::NoCamera,
        E::NotAllowed => CameraFailure::NotAllowed,
        E::Unsupported => CameraFailure::Unsupported,
        E::Backend(s) | E::Decode(s) => CameraFailure::Other(s.clone()),
    }
}

/// The step-down ladder, apart from the thread so it can be tested.
/// It moves one size at a time between `top` (what was asked, or the
/// camera's own when smaller) and the floor (480p, or `top` when that
/// is already below it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ladder {
    quality: Quality,
    top: Quality,
    lossy: u32,
    clean: u32,
}

/// The next size down or up in [`Quality::CAMERA`].
fn neighbour(q: Quality, down: bool) -> Option<Quality> {
    let all = Quality::CAMERA;
    let i = all.iter().position(|c| *c == q)?;
    if down {
        all.get(i + 1).copied()
    } else {
        i.checked_sub(1).and_then(|j| all.get(j).copied())
    }
}

impl Ladder {
    const fn new(top: Quality) -> Self {
        Self {
            quality: top,
            top,
            lossy: 0,
            clean: 0,
        }
    }

    fn floor(&self) -> u32 {
        Quality::CAMERA_FLOOR.height().min(self.top.height())
    }

    /// One health report; the quality to switch to, if it changes.
    fn report(&mut self, worst_loss: f32, viewers: u16) -> Option<Quality> {
        if viewers == 0 {
            return None;
        }
        if worst_loss >= LOSSY {
            self.lossy += 1;
            self.clean = 0;
        } else {
            self.clean += 1;
            self.lossy = 0;
        }
        let next = if self.lossy >= LOSSY_REPORTS_DOWN {
            neighbour(self.quality, true).filter(|q| q.height() >= self.floor())
        } else if self.clean >= CLEAN_REPORTS_UP && self.quality != self.top {
            neighbour(self.quality, false)
        } else {
            None
        }?;
        self.quality = next;
        self.lossy = 0;
        self.clean = 0;
        Some(next)
    }
}

struct Running {
    camera: Box<dyn video::camera::Camera>,
    /// Added to the camera's timestamps, which begin again with each
    /// camera: what is sent never goes back in time.
    epoch_ms: u64,
    /// The last picture's, as sent.
    last_ms: u64,
    /// What it was opened by (Settings → Camera's pick).
    device: Option<String>,
    /// `None`: the preview alone, nothing is sent.
    encoder: Option<Box<dyn VideoEncoder + Send>>,
    mirror: bool,
    preference: EncoderPreference,
    /// What Settings asked for when the device was opened: the device
    /// gives no more than it was opened at, so a bigger ask reopens it.
    asked: Quality,
    ladder: Ladder,
    seq: u32,
    frames: u64,
    announced: bool,
    audience: Audience,
    started: Instant,
    dropped: u64,
    /// The encoder's name, for the telemetry: a thread-local held it.
    encoder_name: &'static str,
}

/// An encoder at `quality`, and its name for the telemetry.
fn encoder_for(
    quality: Quality,
    preference: EncoderPreference,
) -> Result<(Box<dyn VideoEncoder + Send>, &'static str), CameraFailure> {
    match video::codec::PlatformEncoder::new_with(quality, preference, &[]) {
        Ok(enc) => {
            let name = enc.encoder_name();
            info!("camera: encoding with {name} at {quality}");
            Ok((Box::new(enc), name))
        }
        Err(e) => {
            warn!("camera: no encoder: {e}");
            Err(CameraFailure::NoEncoder)
        }
    }
}

struct StartWith {
    device: Option<String>,
    preference: EncoderPreference,
    send: bool,
    mirror: bool,
    quality: Quality,
}

/// The camera's height as the qualities mean it: the short side. A phone
/// held upright gives a picture taller than it is wide, and 480 across
/// was taken for 640 lines.
fn lines_of(camera: &dyn video::camera::Camera) -> u32 {
    let (width, height) = camera.size();
    width.min(height)
}

/// What a camera that delivers `height` can send when `wanted` is
/// asked.
fn top_for(wanted: Quality, height: u32) -> Quality {
    let camera = Quality::camera_for_height(height);
    if camera.height() < wanted.height() {
        camera
    } else {
        wanted
    }
}

fn start(with: &StartWith) -> Result<Running, CameraFailure> {
    let index = pick_camera(with.device.as_deref())?;
    let camera = video::camera::open(index, with.quality.height()).map_err(|e| failure(&e))?;
    // Never above what the camera delivers: the encoder does not
    // upscale, and a 720p label on a 480p picture would be a lie.
    let ladder = Ladder::new(top_for(with.quality, lines_of(&*camera)));
    info!("camera: sending at most {}", ladder.top);
    let (encoder, encoder_name) = if with.send {
        let (encoder, name) = encoder_for(ladder.quality, with.preference)?;
        (Some(encoder), name)
    } else {
        (None, "")
    };
    Ok(Running {
        camera,
        epoch_ms: 0,
        last_ms: 0,
        device: with.device.clone(),
        encoder,
        mirror: with.mirror,
        preference: with.preference,
        asked: with.quality,
        ladder,
        seq: 0,
        frames: 0,
        announced: false,
        audience: Audience::new(Instant::now()),
        started: Instant::now(),
        dropped: 0,
        encoder_name,
    })
}

/// `r` with the camera called `device` in place of its own. That one
/// closes first: a phone opens one at a time.
fn switched(r: Running, device: String, mirror: bool) -> Result<Running, CameraFailure> {
    drop(r.camera);
    let index = pick_camera(Some(&device))?;
    let camera = video::camera::open(index, r.asked.height()).map_err(|e| failure(&e))?;
    let mut encoder = r.encoder;
    if let Some(enc) = encoder.as_mut() {
        enc.force_keyframe();
    }
    Ok(Running {
        camera,
        encoder,
        device: Some(device),
        mirror,
        epoch_ms: next_epoch(r.last_ms),
        ..r
    })
}

/// Where a camera's clock starts when another gave the pictures up to
/// `last_ms`: a picture later.
fn next_epoch(last_ms: u64) -> u64 {
    last_ms + 1_000 / u64::from(video::upright::PHONE_FPS)
}

fn stop(running: Option<Running>, event_tx: &Sender<CameraEvent>) {
    if let Some(r) = running {
        info!(
            "camera: closed after {} s, {} frames sent, {} dropped",
            r.started.elapsed().as_secs(),
            r.frames,
            r.dropped
        );
        let _ = event_tx.send(CameraEvent::Stopped);
    }
}

/// The camera closes for good after a failure: the thread stops and
/// the UI is told why.
fn fail(
    running: &mut Option<Running>,
    event_tx: &Sender<CameraEvent>,
    wake: &WakeFn,
    f: CameraFailure,
) {
    stop(running.take(), event_tx);
    let _ = event_tx.send(CameraEvent::Error(f));
    wake();
}

/// A new encoder at `quality` for a camera that is sending.
fn reencode(r: &mut Running, quality: Quality) -> Result<(), CameraFailure> {
    // The same encoder at the new size: a new one probed every encoder
    // again, two sessions per ladder step.
    let Some(enc) = r.encoder.as_mut() else {
        return Ok(());
    };
    if !enc.set_quality(quality) {
        let (encoder, name) = encoder_for(quality, r.preference)?;
        r.encoder = Some(encoder);
        r.encoder_name = name;
    }
    Ok(())
}

/// One command. `false`: the thread ends.
fn handle(
    control: CameraControl,
    running: &mut Option<Running>,
    event_tx: &Sender<CameraEvent>,
    shared: &CameraShared,
    wake: &WakeFn,
) -> bool {
    match control {
        CameraControl::Start {
            device,
            encoder,
            send,
            mirror,
            quality,
        } => {
            stop(running.take(), event_tx);
            match start(&StartWith {
                device,
                preference: encoder,
                send,
                mirror,
                quality,
            }) {
                Ok(r) => *running = Some(r),
                Err(f) => {
                    warn!("camera: could not start: {f:?}");
                    fail(running, event_tx, wake, f);
                }
            }
        }
        CameraControl::Switch { device, mirror } => {
            let Some(r) = running.take() else {
                return true;
            };
            match switched(r, device, mirror) {
                Ok(r) => *running = Some(r),
                Err(f) => {
                    warn!("camera: could not switch: {f:?}");
                    let _ = event_tx.send(CameraEvent::Stopped);
                    fail(running, event_tx, wake, f);
                }
            }
        }
        CameraControl::Stop => {
            stop(running.take(), event_tx);
            shared.clear();
            wake();
        }
        CameraControl::Options { mirror, quality } => {
            let Some(r) = running.as_mut() else {
                return true;
            };
            r.mirror = mirror;
            // A bigger size than the device was opened at needs it
            // opened again; a smaller one is the encoder's alone. The
            // test read the size after capping it at the device's, and
            // so never passed: raising the quality did nothing.
            let has = lines_of(&*r.camera);
            if quality.height() > has && quality.height() > r.asked.height() {
                let with = StartWith {
                    device: r.device.clone(),
                    preference: r.preference,
                    send: r.encoder.is_some(),
                    mirror,
                    quality,
                };
                stop(running.take(), event_tx);
                match start(&with) {
                    Ok(r) => *running = Some(r),
                    Err(f) => fail(running, event_tx, wake, f),
                }
                return true;
            }
            r.asked = quality;
            let top = top_for(quality, has);
            if top != r.ladder.top {
                r.ladder = Ladder::new(top);
                if let Err(f) = reencode(r, top) {
                    fail(running, event_tx, wake, f);
                }
            }
        }
        CameraControl::Probe { device } => {
            let names = video::camera::list_cameras()
                .map(|list| list.into_iter().map(|c| c.name).collect())
                .unwrap_or_default();
            let _ = event_tx.send(CameraEvent::Cameras(names));
            let heights = match running.as_mut() {
                Some(r) if r.device == device => r.camera.heights(),
                _ => pick_camera(device.as_deref())
                    .ok()
                    .and_then(|i| video::camera::heights(i).ok())
                    .unwrap_or_default(),
            };
            let _ = event_tx.send(CameraEvent::Heights(heights));
            wake();
        }
        CameraControl::ForceKeyframe => {
            if let Some(r) = running.as_mut() {
                r.audience.heard(Instant::now());
                if let Some(enc) = r.encoder.as_mut() {
                    enc.force_keyframe();
                }
            }
        }
        CameraControl::Health {
            worst_loss,
            viewers,
        } => {
            let Some(r) = running.as_mut().filter(|r| r.encoder.is_some()) else {
                return true;
            };
            if viewers > 0 && r.audience.heard(Instant::now()) {
                info!("camera: watched again, encoding");
                if let Some(enc) = r.encoder.as_mut() {
                    enc.force_keyframe();
                }
            }
            if let Some(q) = r.ladder.report(worst_loss, viewers) {
                info!("camera: viewers' loss {worst_loss:.2}, now {q}");
                if let Err(f) = reencode(r, q) {
                    fail(running, event_tx, wake, f);
                }
            }
        }
        CameraControl::Shutdown => {
            stop(running.take(), event_tx);
            return false;
        }
    }
    true
}

fn run(
    rx: &Receiver<CameraControl>,
    event_tx: &Sender<CameraEvent>,
    media_tx: &Sender<MediaOut>,
    shared: &CameraShared,
    wake: &WakeFn,
) {
    let mut running: Option<Running> = None;
    loop {
        // Idle: wait for a command. Running: take what has come, then
        // the next frame (the camera paces the loop).
        let next = if running.is_some() {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        };
        if let Some(control) = next {
            if !handle(control, &mut running, event_tx, shared, wake) {
                return;
            }
            continue;
        }
        let Some(r) = &mut running else {
            continue;
        };
        if let Err(f) = step(r, event_tx, media_tx, shared, wake) {
            warn!("camera: stopped working: {f:?}");
            fail(&mut running, event_tx, wake, f);
        }
    }
}

/// One picture: capture, the self-view, encode, send.
fn step(
    r: &mut Running,
    event_tx: &Sender<CameraEvent>,
    media_tx: &Sender<MediaOut>,
    shared: &CameraShared,
    wake: &WakeFn,
) -> Result<(), CameraFailure> {
    // Who looks is asked first: a picture nobody will see is waited for
    // (the camera paces this loop) but not converted.
    let show = shared.preview_wanted();
    let watched = watched(r);
    if !show && !watched {
        r.camera.skip().map_err(|e| failure(&e))?;
        r.frames += 1;
        return Ok(());
    }
    let mut frame = r.camera.frame().map_err(|e| failure(&e))?;
    r.frames += 1;
    frame.timestamp_ms += r.epoch_ms;
    r.last_ms = frame.timestamp_ms;
    if show {
        self_view(&frame, r.mirror, shared, wake);
    }
    let result = if watched {
        send(r, &frame, event_tx, media_tx, wake)
    } else {
        Ok(())
    };
    r.camera.recycle(frame.data);
    result
}

/// Whether the next picture is encoded: something is sent, and somebody
/// watches it.
fn watched(r: &mut Running) -> bool {
    if r.encoder.is_none() {
        return false;
    }
    let was_resting = r.audience.resting;
    let encode = r.audience.encode(Instant::now(), r.announced);
    if !encode && !was_resting {
        info!("camera: nobody has watched for {UNWATCHED:?}; resting the encoder");
    }
    encode
}

/// `frame` encoded and handed to the network thread.
fn send(
    r: &mut Running,
    frame: &video::Frame,
    event_tx: &Sender<CameraEvent>,
    media_tx: &Sender<MediaOut>,
    wake: &WakeFn,
) -> Result<(), CameraFailure> {
    let Some(encoder) = r.encoder.as_mut() else {
        return Ok(());
    };
    let encoded = encoder
        .encode(frame)
        .map_err(|e| CameraFailure::Other(e.to_string()))?;
    for e in encoded {
        // Too large for the wire: dropped here, before it takes a
        // sequence number (the network thread dropped it after, and the
        // viewers saw a hole), and the encoder's quantizer floor goes
        // up as the share's does, so the next keyframe fits.
        if e.data.len() > protocol::MAX_VIDEO_FRAME_BYTES {
            let limit = protocol::MAX_VIDEO_FRAME_BYTES;
            if let Some(enc) = r.encoder.as_mut() {
                match enc.frame_too_large(e.data.len(), limit) {
                    Some(qp) => warn!(
                        "camera: a frame of {} KB is over the {} KB limit; QP ≥ {qp} from now",
                        e.data.len() / 1000,
                        limit / 1000
                    ),
                    None => debug!(
                        "camera: a frame of {} bytes is too large; dropped",
                        e.data.len()
                    ),
                }
                enc.force_keyframe();
            }
            r.dropped += 1;
            continue;
        }
        if !r.announced {
            // The server is told the size the viewers will decode.
            r.announced = true;
            let _ = event_tx.send(CameraEvent::Started {
                width: e.width.min(u32::from(u16::MAX)) as u16,
                height: e.height.min(u32::from(u16::MAX)) as u16,
                camera: r.camera.name().to_string(),
                mode: format!("{}, sending {}", r.camera.mode(), r.ladder.quality),
                encoder: r.encoder_name.to_string(),
            });
            wake();
        }
        let seq = r.seq;
        r.seq = r.seq.wrapping_add(1);
        let sent = media_tx.try_send(MediaOut::CameraFrame {
            seq,
            is_keyframe: e.is_keyframe,
            width: e.width as u16,
            height: e.height as u16,
            timestamp_ms: e.timestamp_ms as u32,
            data: e.data,
        });
        if sent.is_err() {
            // The network thread is behind: the next frame is a
            // keyframe, so the viewers need not ask for one.
            r.dropped += 1;
            if let Some(enc) = r.encoder.as_mut() {
                enc.force_keyframe();
            }
        }
    }
    Ok(())
}

/// `frame` as the self-view's newest picture, and the UI woken to take
/// it. It reads as a mirror (`mirror`), as every video call shows it;
/// what is sent is not mirrored.
fn self_view(frame: &video::Frame, mirror: bool, shared: &CameraShared, wake: &WakeFn) {
    let mut pixels = shared.next_buffer();
    let (width, height) = video::camera::downscale_rgba_into(
        frame,
        // Before the UI has said: what a small tile takes.
        shared.lines.load(Ordering::Relaxed).max(360),
        mirror,
        &mut pixels,
    );
    if width == 0 || height == 0 {
        shared.recycle(pixels);
        return;
    }
    shared.put((pixels, width, height));
    wake();
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// A three-pixel-wide picture: 1, 2, 3 from left to right.
    fn picture() -> video::Frame {
        video::Frame {
            data: vec![1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3],
            width: 3,
            height: 1,
            timestamp_ms: 0,
            format: video::PixelFormat::Rgba,
        }
    }

    #[test]
    fn another_cameras_pictures_come_after_the_last_ones() {
        // The new camera counts from 0 again; what is sent goes on.
        assert!(next_epoch(5_000) > 5_000);
        assert!(next_epoch(5_000) - 5_000 < 50, "no gap to speak of");
    }

    /// A wake that counts its calls.
    fn counting_wake() -> (WakeFn, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake: WakeFn = Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        (wake, wakes)
    }

    #[test]
    fn the_self_view_is_mirrored_unless_settings_say_not() {
        let shared = CameraShared::default();
        let (wake, _) = counting_wake();
        self_view(&picture(), true, &shared, &wake);
        let (mirrored, width, height) = shared.take_preview().expect("a picture");
        assert_eq!((width, height), (3, 1));
        assert_eq!(mirrored, [3, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1]);
        self_view(&picture(), false, &shared, &wake);
        assert_eq!(shared.take_preview().expect("a picture").0, picture().data);
    }

    /// A camera that delivers `picture()` for as long as it is asked.
    struct Steady {
        name: String,
        /// Pictures turned into RGBA, and pictures let go before that.
        converted: Arc<AtomicUsize>,
        skipped: Arc<AtomicUsize>,
    }

    impl video::camera::Camera for Steady {
        fn frame(&mut self) -> Result<video::Frame, video::camera::CameraError> {
            self.converted.fetch_add(1, Ordering::Relaxed);
            Ok(picture())
        }

        fn skip(&mut self) -> Result<(), video::camera::CameraError> {
            self.skipped.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn size(&self) -> (u32, u32) {
            (3, 1)
        }

        fn name(&self) -> &str {
            &self.name
        }

        fn heights(&mut self) -> Vec<u32> {
            vec![1]
        }

        fn mode(&self) -> String {
            String::new()
        }
    }

    /// An encoder that takes every frame and hands nothing out.
    struct Swallow;

    impl VideoEncoder for Swallow {
        fn encode(
            &mut self,
            _frame: &video::Frame,
        ) -> Result<Vec<video::EncodedFrame>, video::CodecError> {
            Ok(Vec::new())
        }

        fn force_keyframe(&mut self) {}
    }

    /// Settings → Camera's preview: the camera open, nothing encoded.
    fn previewing() -> Running {
        Running {
            camera: Box::new(Steady {
                name: "steady".to_string(),
                converted: Arc::default(),
                skipped: Arc::default(),
            }),
            epoch_ms: 0,
            last_ms: 0,
            device: None,
            encoder: None,
            mirror: true,
            preference: EncoderPreference::default(),
            asked: Quality::Cam240,
            ladder: Ladder::new(Quality::Cam240),
            seq: 0,
            frames: 0,
            announced: false,
            audience: Audience::new(Instant::now()),
            started: Instant::now(),
            dropped: 0,
            encoder_name: "",
        }
    }

    #[test]
    fn an_unwatched_camera_rests_and_starts_again_with_a_keyframe() {
        let t0 = Instant::now();
        let mut a = Audience::new(t0);
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(a.encode(at(10), false), "not yet announced: always encoded");
        assert!(a.encode(at(2), true), "heard of at the start");
        assert!(!a.encode(at(4), true), "three seconds unheard: rests");
        assert!(a.heard(at(5)), "a viewer: begin again with a keyframe");
        assert!(a.encode(at(5), true));
        assert!(!a.heard(at(6)), "watched all along: no extra keyframe");
        assert!(a.encode(at(8), true));
    }

    #[test]
    fn every_frame_is_a_self_view_picture_while_one_is_shown_and_none_is_made_while_not() {
        let mut r = previewing();
        let (event_tx, _event_rx) = unbounded();
        let (media_tx, _media_rx) = unbounded();
        let shared = CameraShared::default();
        let (wake, wakes) = counting_wake();
        let mut one_frame = || step(&mut r, &event_tx, &media_tx, &shared, &wake).expect("a frame");

        // Nothing on screen shows it: no picture, and the UI sleeps.
        for _ in 0..4 {
            one_frame();
        }
        assert_eq!(
            wakes.load(Ordering::Relaxed),
            0,
            "woken with nothing to show"
        );
        assert!(shared.take_preview().is_none());

        // Shown: a picture and a wake for each frame, not every second
        // one (the self-view ran at half the camera's rate).
        shared.set_preview_wanted(true);
        for shown in 1..=4 {
            one_frame();
            assert_eq!(wakes.load(Ordering::Relaxed), shown);
            let (pixels, ..) = shared.take_preview().expect("a picture for every frame");
            shared.recycle(pixels);
        }

        // Out of sight again: it stops with the next frame.
        shared.set_preview_wanted(false);
        one_frame();
        assert_eq!(wakes.load(Ordering::Relaxed), 4);
        assert!(shared.take_preview().is_none());
    }

    #[test]
    fn a_picture_nobody_looks_at_is_not_converted() {
        let (converted, skipped) = (Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default());
        let mut r = previewing();
        r.camera = Box::new(Steady {
            name: "steady".to_string(),
            converted: Arc::clone(&converted),
            skipped: Arc::clone(&skipped),
        });
        r.encoder = Some(Box::new(Swallow));
        let (event_tx, _event_rx) = unbounded();
        let (media_tx, _media_rx) = unbounded();
        let shared = CameraShared::default();
        let (wake, _) = counting_wake();
        let frame = |r: &mut Running| {
            step(r, &event_tx, &media_tx, &shared, &wake).expect("a frame");
            let count = |c: &AtomicUsize| c.swap(0, Ordering::Relaxed);
            (count(&converted), count(&skipped))
        };
        assert_eq!(frame(&mut r), (1, 0), "the server hears of it by a frame");
        r.announced = true;
        assert_eq!(frame(&mut r), (1, 0), "watched");
        r.audience.heard = Instant::now()
            .checked_sub(UNWATCHED * 2)
            .expect("up for longer than that");
        assert_eq!(frame(&mut r), (0, 1), "nobody watches, no self-view");
        shared.set_preview_wanted(true);
        assert_eq!(frame(&mut r), (1, 0), "our own tile shows it");
        shared.set_preview_wanted(false);
        assert_eq!(frame(&mut r), (0, 1));
        r.audience.heard(Instant::now());
        assert_eq!(frame(&mut r), (1, 0), "a viewer came back");
    }

    #[test]
    fn the_self_view_keeps_the_newest_picture_and_its_buffers_go_round() {
        let shared = CameraShared::default();
        let (wake, _) = counting_wake();
        // The UI is busy: the second picture replaces the first, in
        // the first's buffer.
        self_view(&picture(), true, &shared, &wake);
        let first = shared.preview.lock().unwrap().as_ref().unwrap().0.as_ptr();
        self_view(&picture(), false, &shared, &wake);
        let (newest, ..) = shared.take_preview().expect("the newest");
        assert_eq!(
            newest,
            picture().data,
            "the picture taken is the last one made"
        );
        assert_eq!(newest.as_ptr(), first, "written over, not allocated again");
        assert!(shared.take_preview().is_none(), "one picture waits at most");
        // The UI hands the buffer back: the next picture is written
        // into it.
        shared.recycle(newest);
        self_view(&picture(), true, &shared, &wake);
        assert_eq!(shared.take_preview().expect("a picture").0.as_ptr(), first);
        // The camera closes: nothing waits and nothing is kept.
        self_view(&picture(), true, &shared, &wake);
        shared.clear();
        assert!(shared.take_preview().is_none());
        assert!(shared.spare.lock().unwrap().is_none());
    }

    #[test]
    fn loss_steps_down_a_size_at_a_time_to_480p_and_back_up() {
        let mut l = Ladder::new(Quality::Cam1080);
        for _ in 0..2 {
            assert_eq!(l.report(0.2, 2), None);
        }
        assert_eq!(l.report(0.2, 2), Some(Quality::Cam720));
        for _ in 0..2 {
            assert_eq!(l.report(0.2, 2), None);
        }
        assert_eq!(l.report(0.2, 2), Some(Quality::Cam480));
        // At the floor: no further.
        for _ in 0..10 {
            assert_eq!(l.report(0.9, 2), None);
        }
        assert_eq!(l.quality, Quality::Cam480);
        for _ in 0..14 {
            assert_eq!(l.report(0.0, 2), None);
        }
        assert_eq!(l.report(0.0, 2), Some(Quality::Cam720));
        for _ in 0..14 {
            l.report(0.0, 2);
        }
        assert_eq!(l.report(0.0, 2), Some(Quality::Cam1080));
        for _ in 0..30 {
            assert_eq!(l.report(0.0, 2), None);
        }
    }

    #[test]
    fn a_240p_camera_stays_at_240p_and_a_small_camera_caps_the_size() {
        let mut l = Ladder::new(Quality::Cam240);
        for _ in 0..10 {
            assert_eq!(l.report(0.9, 2), None);
        }
        assert_eq!(top_for(Quality::Cam1080, 720), Quality::Cam720);
        assert_eq!(top_for(Quality::Cam720, 1080), Quality::Cam720);
        assert_eq!(top_for(Quality::Cam720, 240), Quality::Cam240);
    }

    #[test]
    fn three_lossy_reports_step_down_and_fifteen_clean_ones_step_back() {
        let mut l = Ladder::new(Quality::Cam720);
        assert_eq!(l.report(0.2, 2), None);
        assert_eq!(l.report(0.2, 2), None);
        assert_eq!(l.report(0.2, 2), Some(Quality::Cam480));
        for _ in 0..14 {
            assert_eq!(l.report(0.0, 2), None);
        }
        assert_eq!(l.report(0.0, 2), Some(Quality::Cam720));
    }

    #[test]
    fn a_clean_report_breaks_a_lossy_run_and_nobody_watching_counts_for_nothing() {
        let mut l = Ladder::new(Quality::Cam720);
        l.report(0.2, 1);
        l.report(0.2, 1);
        assert_eq!(l.report(0.0, 1), None);
        assert_eq!(l.report(0.2, 1), None);
        assert_eq!(l.report(0.9, 0), None);
        assert_eq!(l.quality, Quality::Cam720);
    }
}
