//! Audio output: packet buffers → decode at pull → mix → gain → limit → resample → playback.
//!
//! Asks the device for 48 kHz first (see [`crate::device`]); only devices
//! that cannot do 48 kHz get a resampler on this path.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, SupportedStreamConfig};
use crossbeam_channel::Receiver;
use dasp_sample::{FromSample, Sample as DaspSample, ToSample};
use log::{debug, error, info};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::latch::{Ring, Wait};
use crate::loopback::{LoopbackDelay, LOOPBACK_DELAY};
use crate::processor::limiter::Limiter;
use crate::resampler::{frames_for_ms, Chunk, Resampler};
use crate::sounds::{SoundBank, SoundType};
use crate::stats::AudioStats;
use crate::stream::mix::MixBus;
use crate::transport::jitter_buffer::{AdaptiveJitterBuffer, PeerTable};
use crate::transport::packet::AudioPacket;
use crate::{PcmFrame, OPUS_SAMPLE_RATE};

/// Samples pulled from the jitter buffer per hop (10 ms at 48 kHz). The
/// codec frame is 20 ms; the packet buffers stage decoded PCM so the hop
/// and the frame stay decoupled.
const HOP: usize = 480;

/// Ring fill the worker keeps ahead of the device when callbacks are
/// small (≤ 10 ms): two desktop periods of cushion.
const BASE_FILL_MS: usize = 20;
/// What the worker keeps beyond one callback when callbacks are large:
/// the time it has to wake up and refill after each one.
const REFILL_MARGIN_MS: usize = 10;

/// The jitter buffer's bookkeeping cadence: `adapt()` is tuned for one
/// call per 10 ms of wall time.
const ADAPT_TICK: Duration = Duration::from_millis(10);
/// Ticks one wake may catch up: the safety wait's worth. Past that (a
/// device that stopped calling back for longer) the cadence restarts.
const MAX_CATCH_UP_TICKS: u32 = 20;

pub struct AudioOutput {
    /// cpal's device and the config it opens at: asked in `start_cpal`,
    /// only when the cpal path runs — a native backend (Windows, a
    /// phone's call path) finds its device by itself, and resolving it
    /// was a device enumeration per open on the phones. Asked first, a cpal failure kept the native path from ever being
    /// tried: after a device change, cpal's default-device activation
    /// failed on every retry ("Cannot change thread mode after it is
    /// set") until the app restarted (PRODUCTION-PLAN.md CLI-12).
    cpal: Option<(Device, SupportedStreamConfig)>,
    /// The user's device selection (`None` = follow the OS default), for
    /// the native backend's own device lookup (and cpal's, late).
    device_name: Option<String>,
    /// Windows: no device picked means the Default Communications
    /// Device (`communications_default` in lib.rs), else the console
    /// default.
    #[cfg(windows)]
    communications_default: bool,
    /// cpal stream, when the cpal backend is in use.
    stream: Option<Stream>,
    /// Native backend stream, when it opened successfully (Windows).
    #[cfg(windows)]
    native: Option<crate::native::wasapi::NativeRender>,
    /// The voice-call stream (Android `native::aaudio`, iOS
    /// `native::vpio`), when the session wants the platform's echo
    /// canceller and it opened.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    native_voice: Option<crate::native::VoiceRender>,
    /// Open on the platform's voice-call path (`aec::wants_aec`). On a
    /// phone this output then also plays the watched stream
    /// (`stream::mix`).
    #[cfg_attr(
        not(any(windows, target_os = "android", target_os = "ios")),
        allow(dead_code)
    )]
    voice: bool,
    /// An output that only keeps the app alive and plays chimes (the
    /// iPhone's lobby): opened with long buffers (`set_quiet`).
    quiet: bool,
    packet_rx: Option<Receiver<(AudioPacket, Instant)>>,
    loopback_rx: Option<Receiver<PcmFrame>>,
    sound_rx: Option<Receiver<SoundType>>,
    /// The chimes, decoded once per engine (`VoiceChat`): every open
    /// built the 630 KB bank again, a phone at each join and leave.
    sounds: Arc<SoundBank>,

    ring_producer: Option<Producer<f32>>,
    ring_consumer: Option<Consumer<f32>>,
    ring_capacity: usize,

    /// Wake latch: playback callback → worker ("ring space freed").
    wake_tx: Option<Ring>,
    wake_rx: Option<Wait>,
    /// Our own ring of the latch, as in `AudioInput`: a stop wakes the
    /// worker at once, and the latch never goes dead under it.
    stop_ring: Option<Ring>,
    /// Largest playback callback seen, in device frames (0 = none yet,
    /// or a backend that does not report — the native WASAPI render).
    /// The worker sizes its ring fill and the jitter floor from it.
    callback_frames: Arc<AtomicUsize>,

    // Worker
    worker_thread: Option<thread::JoinHandle<()>>,
    should_stop: Arc<AtomicBool>,

    // Settings
    /// Each peer's volume and mute, and who left (`PeerTable`).
    peers: Arc<PeerTable>,
    /// Master output gain (f32 bits). Applied after mixing.
    output_gain: Arc<AtomicU32>,
    /// When true, the worker pushes silence instead of decoding/mixing.
    deafened: Arc<AtomicBool>,

    // Stats
    stats: Arc<AudioStats>,
}

impl AudioOutput {
    #[allow(clippy::too_many_arguments)]
    // Opens nothing (see the `cpal` field): the `Result` is the callers'.
    #[allow(clippy::unnecessary_wraps)]
    pub fn new(
        device_name: Option<&str>,
        packet_rx: Receiver<(AudioPacket, Instant)>,
        loopback_rx: Receiver<PcmFrame>,
        sound_rx: Receiver<SoundType>,
        sounds: Arc<SoundBank>,
        peers: Arc<PeerTable>,
        stats: Arc<AudioStats>,
        output_gain: f32,
        voice: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // Asked by `start_cpal` only (see the field). The native backends
        // run at 48 kHz (the engine converts); `start_cpal` grows the
        // ring if cpal's rate needs more.
        let cpal: Option<(Device, SupportedStreamConfig)> = None;
        let ring_size = ring_size_for(
            cpal.as_ref()
                .map_or(OPUS_SAMPLE_RATE, |(_, config)| config.sample_rate()),
        );
        let (ring_producer, ring_consumer) = RingBuffer::new(ring_size);
        // Wake latch: playback callback pings this after draining the ring;
        // the worker refills on it and on nothing else.
        // The callback's ring is gated: silent while the worker rests
        // with nothing to play. The stop's and the packets' are
        // not.
        let (stop_ring, wake_rx) = crate::latch::latch();
        let wake_tx = stop_ring.gated();

        Ok(Self {
            cpal,
            device_name: device_name.map(String::from),
            #[cfg(windows)]
            communications_default: false,
            stream: None,
            #[cfg(windows)]
            native: None,
            #[cfg(any(target_os = "android", target_os = "ios"))]
            native_voice: None,
            voice,
            quiet: false,
            ring_producer: Some(ring_producer),
            ring_consumer: Some(ring_consumer),
            ring_capacity: ring_size,
            stop_ring: Some(stop_ring),
            wake_tx: Some(wake_tx),
            wake_rx: Some(wake_rx),
            callback_frames: Arc::new(AtomicUsize::new(0)),
            worker_thread: None,
            should_stop: Arc::new(AtomicBool::new(false)),
            peers,
            output_gain: Arc::new(AtomicU32::new(output_gain.to_bits())),
            deafened: Arc::new(AtomicBool::new(false)),
            stats,
            packet_rx: Some(packet_rx),
            loopback_rx: Some(loopback_rx),
            sound_rx: Some(sound_rx),
            sounds,
        })
    }

    /// Friendly name of the device actually opened (native backend's
    /// report when in use, otherwise cpal's), for follow-the-default.
    pub fn opened_device_name(&self) -> Option<String> {
        #[cfg(windows)]
        if let Some(n) = self.native.as_ref() {
            return Some(n.device_name.clone());
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let Some(n) = self.native_voice.as_ref() {
            return Some(n.device_name.clone());
        }
        crate::device_name(&self.cpal.as_ref()?.0)
    }

    /// Windows: what "Default" means for this stream (call before
    /// `start`).
    #[cfg(windows)]
    pub fn set_communications_default(&mut self, on: bool) {
        self.communications_default = on;
    }

    /// Long buffers for an output nothing listens to closely: the
    /// lobby's on a phone that keeps one open (D51). Before `start`.
    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    /// Windows: this stream is a call to the system, and Windows would
    /// not take "do not lower the other apps" for it — Windows 10, which
    /// has no such request (`AecReport::lowers_others`). A plain stream
    /// lowers nobody, cpal's fallback included.
    #[must_use]
    #[cfg_attr(not(windows), allow(clippy::unused_self))]
    pub fn lowers_others(&self) -> bool {
        #[cfg(windows)]
        {
            self.voice && self.native.as_ref().is_some_and(|n| !n.keeps_others)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// A ring for whoever feeds the worker (the packets, the chimes):
    /// it wakes a worker resting with nothing to play, and nothing else.
    pub(crate) fn doorbell(&self) -> Option<Ring> {
        self.stop_ring.clone()
    }

    pub fn output_gain_handle(&self) -> Arc<AtomicU32> {
        self.output_gain.clone()
    }

    pub fn deafened_handle(&self) -> Arc<AtomicBool> {
        self.deafened.clone()
    }

    pub fn start(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.stats
            .output_stream_failed
            .store(false, Ordering::Relaxed);

        #[cfg(windows)]
        {
            match self.start_native() {
                Ok(()) => {
                    RENDER_FALLBACK_SAID.store(false, std::sync::atomic::Ordering::Relaxed);
                    return Ok(());
                }
                // Once a streak: a device that is not there is tried
                // again and again.
                Err(e) if RENDER_FALLBACK_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) => {
                    log::debug!("Native WASAPI render unavailable ({e}); using cpal");
                }
                Err(e) => log::warn!("Native WASAPI render unavailable ({e}); using cpal"),
            }
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if self.voice {
            match self.start_native_voice() {
                Ok(()) => return Ok(()),
                Err(e) => log::warn!("Voice-call playback unavailable ({e}); using cpal"),
            }
        }
        self.start_cpal()
    }

    /// Android and iOS: the speaker on the voice-call path
    /// (`native::aaudio`, `native::vpio`), the render half — the
    /// reference — of what the platform's echo canceller needs. On
    /// failure the ring and latch go back for the cpal path.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn start_native_voice(&mut self) -> Result<(), String> {
        let consumer = self
            .ring_consumer
            .take()
            .ok_or("ring consumer already taken")?;
        let wake_tx = self.wake_tx.take().ok_or("wake sender already taken")?;
        // Prime before the stream starts pulling (the rate is the one we
        // ask for; AAudio and VPIO convert if the device runs at another).
        self.prime_ring(crate::OPUS_SAMPLE_RATE);
        match crate::native::VoiceRender::start(
            consumer,
            wake_tx,
            self.stats.clone(),
            self.callback_frames.clone(),
        ) {
            Ok(native) => {
                let rate = native.sample_rate;
                self.native_voice = Some(native);
                self.spawn_worker_for(rate);
                Ok(())
            }
            Err(err) => {
                self.ring_consumer = Some(err.consumer);
                self.wake_tx = Some(err.wake_tx);
                Err(err.reason)
            }
        }
    }

    /// Windows: play through our own MMCSS thread (see `native::wasapi`).
    /// The engine converts from 48 kHz for us, so the worker normally runs
    /// without a resampler. On failure the ring and latch are handed back
    /// untouched for the cpal path.
    #[cfg(windows)]
    fn start_native(&mut self) -> Result<(), String> {
        let consumer = self
            .ring_consumer
            .take()
            .ok_or("ring consumer already taken")?;
        let wake_tx = self.wake_tx.take().ok_or("wake sender already taken")?;
        match crate::native::wasapi::NativeRender::start(
            self.device_name.as_deref(),
            self.voice,
            self.communications_default,
            consumer,
            wake_tx,
            self.stats.clone(),
        ) {
            Ok(native) => {
                let rate = native.sample_rate;
                self.native = Some(native);
                self.prime_ring(rate);
                self.spawn_worker_for(rate);
                Ok(())
            }
            Err(err) => {
                self.ring_consumer = Some(err.consumer);
                self.wake_tx = Some(err.wake_tx);
                Err(err.reason)
            }
        }
    }

    fn start_cpal(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        // cpal is asked only now (see the `cpal` field) — and its rate
        // can want a bigger ring than the 48 kHz one `new()` made.
        // Nothing holds the ring yet.
        if self.cpal.is_none() {
            // cpal's default is the console one; with "Default" meaning
            // the communications device (`communications_default`) this
            // fallback opened another device than voice follows, and the
            // echo report described streams that were not there. That device, by name — cpal brings COM up
            // on this thread before it is asked.
            #[cfg(windows)]
            let name = self.device_name.clone().or_else(|| {
                self.communications_default
                    .then(|| {
                        let _ = cpal::default_host().default_output_device();
                        crate::native::wasapi::communications_default_name(false)
                    })
                    .flatten()
            });
            #[cfg(not(windows))]
            let name = self.device_name.clone();
            let (device, config) = open_cpal(name.as_deref())?;
            let size = ring_size_for(config.sample_rate());
            if size > self.ring_capacity
                && self.ring_producer.is_some()
                && self.ring_consumer.is_some()
            {
                let (producer, consumer) = RingBuffer::new(size);
                self.ring_producer = Some(producer);
                self.ring_consumer = Some(consumer);
                self.ring_capacity = size;
            }
            self.cpal = Some((device, config));
        }
        let config = &self.cpal.as_ref().ok_or("no cpal device")?.1;
        let sample_rate = config.sample_rate();
        let channels = config.channels();
        let format = config.sample_format();

        self.prime_ring(sample_rate);
        // Start producer worker BEFORE the stream so it's ready when callbacks arrive
        self.spawn_worker_for(sample_rate);

        let stream = match format {
            SampleFormat::I16 => self.build_stream::<i16>(sample_rate, channels)?,
            SampleFormat::U16 => self.build_stream::<u16>(sample_rate, channels)?,
            SampleFormat::F32 => self.build_stream::<f32>(sample_rate, channels)?,
            _ => return Err(format!("Unsupported format: {format:?}").into()),
        };

        stream.play()?;
        self.stream = Some(stream);
        Ok(())
    }

    /// Prime the ring with one target fill of silence so the first
    /// device period isn't a guaranteed underrun ("Underruns 1" forever).
    fn prime_ring(&mut self, sample_rate: u32) {
        if let Some(producer) = self.ring_producer.as_mut() {
            let silence = vec![0.0f32; (sample_rate as usize * 20) / 1000];
            let _ = producer.push_partial_slice(&silence);
        }
    }

    /// Spawn the mix/decode worker filling the ring at `device_sample_rate`.
    fn spawn_worker_for(&mut self, device_sample_rate: u32) {
        // Phones, when the call stream itself opened: a stream beside
        // the call would be media (wrong volume, route, no echo
        // cancellation) — ANDROID-SPEC.md D56, IOS-SPEC.md D52. The cpal
        // fallback is media too; the stream keeps its own output then.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let on_call_path = self.voice && self.native_voice.is_some();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let on_call_path = false;
        let streams = on_call_path
            .then(|| self.doorbell())
            .flatten()
            .map(|doorbell| (&crate::stream::mix::BUS, doorbell));
        if let (
            Some(ring_producer),
            Some(packet_rx),
            Some(loopback_rx),
            Some(sound_rx),
            Some(wake_rx),
        ) = (
            self.ring_producer.take(),
            self.packet_rx.take(),
            self.loopback_rx.take(),
            self.sound_rx.take(),
            self.wake_rx.take(),
        ) {
            let handle = Self::spawn_worker(WorkerParts {
                ring_producer,
                packet_rx,
                loopback_rx,
                sound_rx,
                sounds: self.sounds.clone(),
                wake_rx,
                callback_frames: self.callback_frames.clone(),
                peers: self.peers.clone(),
                stats: self.stats.clone(),
                should_stop: self.should_stop.clone(),
                ring_capacity: self.ring_capacity,
                device_sample_rate,
                output_gain: self.output_gain.clone(),
                deafened: self.deafened.clone(),
                streams,
            });
            self.worker_thread = Some(handle);
        }
    }

    fn build_stream<T>(
        &mut self,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Stream, Box<dyn std::error::Error>>
    where
        T: DaspSample + FromSample<f32> + ToSample<f32> + Send + 'static + cpal::SizedSample,
    {
        let (device, device_config) = self.cpal.as_ref().ok_or("no cpal device")?;
        let config = cpal::StreamConfig {
            channels,
            sample_rate,
            // ~10 ms when the device advertises a supported range;
            // untouched (Default) when it doesn't. See platform.rs.
            buffer_size: if self.quiet {
                crate::platform::request_quiet_buffer(device_config.buffer_size())
            } else {
                crate::platform::request_low_latency_buffer(
                    device_config.buffer_size(),
                    sample_rate,
                )
            },
        };

        // The worker keeps at least one callback queued: the pump tells
        // it when the device starts asking for more (AAudio picks its
        // own callback size, and may vary it). Its scratch is allocated
        // here, outside the callback.
        let mut pump = crate::native::pump::RenderPump::new(
            self.ring_consumer
                .take()
                .ok_or("Ring consumer already taken")?,
            self.wake_tx.take().ok_or("Wake sender already taken")?,
            self.stats.clone(),
            Some(self.callback_frames.clone()),
        );
        let stats_err = self.stats.clone();
        let ch = channels as usize;
        // cpal's render thread runs our callback; promote it on first entry.
        let mut promoted = false;

        let stream = device.build_output_stream(
            config,
            move |data: &mut [T], _: &_| {
                if !promoted {
                    promoted = true;
                    crate::platform::promote_callback_thread(HOP as u32, sample_rate);
                }
                // The ring into the buffer, the voice on the front pair
                // (cpal does not expose the channel mask: the standard
                // order is assumed), the meter, and the worker woken
                // (`pump`).
                pump.pull_mono(data.len() / ch, |i, sample| {
                    crate::native::pump::front_pair(
                        &mut data[i * ch..(i + 1) * ch],
                        T::from_sample(sample),
                        T::EQUILIBRIUM,
                    );
                });
            },
            // Counted, not logged, and not as underruns (see the same
            // closure in `input.rs`; review 2026-10, P3-33).
            // An invalidated stream is reopened as a lost device is
            // (the same closure in `input.rs`).
            move |err| {
                if matches!(
                    err.kind(),
                    cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                ) {
                    stats_err.flag(crate::stats::Health::OutputFailed);
                } else {
                    stats_err.output_errors.fetch_add(1, Ordering::Relaxed);
                }
            },
            None,
        )?;

        Ok(stream)
    }

    fn spawn_worker(parts: WorkerParts) -> thread::JoinHandle<()> {
        crate::platform::spawn_named("voice-output", move || worker_loop(parts))
    }
}

/// A received packet older than this when the worker drains it is
/// dropped, not played.
const STALE_PACKET: Duration = Duration::from_millis(500);

/// The resting worker's wait: the wakes left in a silent room (two a
/// second, from a hundred), and the latest a microphone test's first
/// frame is picked up.
const RESTING_WAIT: Duration = Duration::from_millis(500);

/// Everything the output worker owns, bundled so `spawn_worker` stays
/// under the argument-count lint without losing the names.
struct WorkerParts {
    ring_producer: Producer<f32>,
    packet_rx: Receiver<(AudioPacket, Instant)>,
    loopback_rx: Receiver<PcmFrame>,
    sound_rx: Receiver<SoundType>,
    sounds: Arc<SoundBank>,
    wake_rx: Wait,
    callback_frames: Arc<AtomicUsize>,
    peers: Arc<PeerTable>,
    stats: Arc<AudioStats>,
    should_stop: Arc<AtomicBool>,
    ring_capacity: usize,
    device_sample_rate: u32,
    output_gain: Arc<AtomicU32>,
    deafened: Arc<AtomicBool>,
    /// The watched streams whose audio is added to every hop
    /// (`stream::mix`), and the ring they wake this worker with.
    streams: Option<(&'static MixBus, Ring)>,
}

#[allow(clippy::too_many_lines)] // one straight-line real-time loop
fn worker_loop(parts: WorkerParts) {
    let WorkerParts {
        mut ring_producer,
        packet_rx,
        loopback_rx,
        sound_rx,
        sounds,
        wake_rx,
        callback_frames,
        peers,
        stats,
        should_stop,
        ring_capacity,
        device_sample_rate,
        output_gain,
        deafened,
        streams,
    } = parts;

    // While held, stream decoders play into this output (`stream::mix`).
    let streams = streams.map(|(bus, doorbell)| {
        debug!("Output worker mixes stream audio (call path)");
        (bus, bus.mixer(doorbell))
    });
    let streams_idle = || streams.as_ref().is_none_or(|(bus, _)| bus.is_idle());

    let mut jitter_buffer = AdaptiveJitterBuffer::new(OPUS_SAMPLE_RATE as usize, 10, peers);

    // Decoded once per engine, shared by every output it opens.
    let sound_bank = &*sounds;

    // Currently playing notification: (which, cursor into the bank's PCM)
    let mut playing: Option<(SoundType, usize)> = None;

    // Build output resampler EAGERLY (not in the audio callback)
    let needs_resample = device_sample_rate != OPUS_SAMPLE_RATE;
    let mut resampler = needs_resample
        .then(|| {
            let chunk = Chunk::Output(frames_for_ms(device_sample_rate, 10));
            Resampler::<1>::new(OPUS_SAMPLE_RATE, device_sample_rate, chunk)
        })
        .and_then(|built| {
            built
                .inspect_err(|e| error!("Failed to create output resampler: {e}"))
                .ok()
        });
    // A hop at the device's rate.
    let mut resampled: Vec<f32> =
        Vec::with_capacity(resampler.as_ref().map_or(0, |r| 4 * r.output_frames_max()));

    let high_wm = ring_capacity * 85 / 100;
    // Ring fill to keep ahead of the device, and how many hops one pass
    // may produce; both follow the callback size (see `Cushion`).
    let mut cushion = Cushion::for_callback(0, device_sample_rate, high_wm);
    let mut known_callback = 0usize;
    let mut hop_buf = vec![0.0f32; HOP];
    let mut output_limiter = Limiter::new();
    let mut next_tick = Instant::now();
    // A microphone test's voice waits here on a phone (`loopback`).
    let mut loopback = LoopbackDelay::new(LOOPBACK_DELAY);
    // Resting: nothing to play, the device callback's ring silent.
    let mut resting = false;

    // Audio-class scheduling: MMCSS "Pro Audio" on Windows, real-time
    // policy on macOS/Linux, nice −16 on Android. This thread now
    // decodes every peer, so it needs the priority more than it used to.
    let _rt = crate::platform::promote_current_thread(HOP as u32, OPUS_SAMPLE_RATE);

    debug!("Output worker started (device {device_sample_rate}Hz, resample={needs_resample})");
    while !should_stop.load(Ordering::Relaxed) {
        // Drain ALL inbound packets into the jitter buffer. Arrival was
        // stamped at intake; the packet buffers sort by sequence.
        while let Ok((packet, arrival)) = packet_rx.try_recv() {
            // Queued while no output was open (a device change, a
            // phone's move between rooms): played now it would be old
            // news, half a second and more late.
            if arrival.elapsed() > STALE_PACKET {
                continue;
            }
            jitter_buffer.push_packet(packet, arrival);
        }
        let now = Instant::now();
        while let Ok(frame) = loopback_rx.try_recv() {
            loopback.push(&frame, now);
        }
        while let Some(frame) = loopback.pop_due(now) {
            jitter_buffer.push_loopback(&frame);
        }

        // Check for new notification sounds (latest wins)
        while let Ok(sound) = sound_rx.try_recv() {
            if !sound_bank.get(sound).is_empty() {
                playing = Some((sound, 0));
                log::debug!("Playing notification: {sound:?}");
            }
        }

        // Fill the ring up to a target level, not just one hop.
        // The device callback drains the ring at its hardware clock
        // rate and wakes us after each drain. By filling multiple hops
        // per wake when the ring is low, we absorb OS scheduler jitter
        // and clock drift without underruns.
        //
        // The target follows the device's callback size: 20 ms (two
        // desktop periods) while callbacks are ≤ 10 ms, one callback +
        // 10 ms beyond that. A fixed 20 ms against Android's 40 ms
        // callbacks left every callback half silence (2026-10-05).
        let seen = callback_frames.load(Ordering::Relaxed);
        if seen != known_callback {
            known_callback = seen;
            cushion = Cushion::for_callback(seen, device_sample_rate, high_wm);
            jitter_buffer.set_pull_burst(cushion.burst_48k, HOP);
            let ms = |frames: usize| frames as f32 * 1000.0 / device_sample_rate as f32;
            info!(
                "Output callbacks of {seen} frames ({:.1} ms): keeping {:.1} ms queued, jitter floor {:.1} ms",
                ms(seen),
                ms(cushion.target_fill),
                jitter_buffer.min_target_ms(),
            );
        }

        let t_hop = Instant::now();
        for _ in 0..cushion.max_hops {
            // Stop if ring is sufficiently full
            let current_fill = ring_capacity - ring_producer.slots();
            if current_fill >= cushion.target_fill || current_fill >= high_wm {
                break;
            }

            // Pull 10 ms from the jitter buffer (decoding as it goes).
            // Deafened still pulls: the buffers must keep draining and
            // the decoders must keep state; the audio is just discarded.
            jitter_buffer.pull_mixed(HOP, &mut hop_buf);
            if deafened.load(Ordering::Relaxed) {
                hop_buf.fill(0.0);
            }

            // Mix notification sound into hop buffer (at 48 kHz,
            // before gain so it respects the master volume).
            // Notifications play even when deafened — you should
            // still hear join/leave events.
            let mut sound_finished = false;
            if let Some((sound, cursor)) = playing.as_mut() {
                let samples = sound_bank.get(*sound);
                let remaining = samples.len().saturating_sub(*cursor);
                let to_mix = remaining.min(HOP);
                for (slot, &s) in hop_buf[..to_mix].iter_mut().zip(&samples[*cursor..]) {
                    // No clamp here: the limiter downstream is the
                    // one place that controls the summed level.
                    *slot += s;
                }
                *cursor += to_mix;
                sound_finished = *cursor >= samples.len();
            }
            if sound_finished {
                playing = None;
            }

            // Apply master output gain (always — notifications
            // need gain even when deafened).
            // Gain BEFORE the limiter: the limiter must see the
            // level the listener will hear, otherwise a gain > 1
            // re-amplifies the limited signal straight into a hard
            // clip and the "limiter" audibly does nothing.
            let gain = f32::from_bits(output_gain.load(Ordering::Relaxed));
            if (gain - 1.0).abs() > f32::EPSILON {
                for s in &mut hop_buf {
                    *s *= gain;
                }
            }
            // A watched stream (phones, call path): after deafen and the
            // voice volume, which a stream ignores (it has its own), and
            // before the limiter, which must see the sum.
            if let Some((bus, _)) = &streams {
                bus.mix_into(&mut hop_buf);
            }
            output_limiter.process_samples(&mut hop_buf);

            // Chunked push; the ring-full remainder is dropped (the fill
            // gate above makes that rare).
            if let Some(r) = resampler.as_mut() {
                resampled.clear();
                if let Err(e) = r.push(&hop_buf, &mut resampled) {
                    error!("Output resampler: {e}");
                }
                let _ = ring_producer.push_partial_slice(&resampled);
            } else {
                let _ = ring_producer.push_partial_slice(&hop_buf);
            }
        }
        // Wall time of one refill pass (decode + mix + limit). Replaces
        // the old per-packet decode timing; the same `last_decode_us`
        // slot is reused so the debug overlay keeps working.
        stats
            .last_decode_us
            .store(t_hop.elapsed().as_micros() as u64, Ordering::Relaxed);

        // ── Bookkeeping per 10 ms of wall time ───
        // The worker wakes on the device's callbacks (10 ms on the
        // desktop, up to 40 ms on Android) and on nothing else but the
        // safety wait: no timer of its own. adapt() is
        // tuned for a 10 ms cadence, so each wake runs it once for every
        // 10 ms that went by since the last.
        let now = Instant::now();
        if now >= next_tick {
            {
                stats
                    .jitter_buffer_occupancy_ms
                    .store(jitter_buffer.occupancy_ms() as usize, Ordering::Relaxed);
                stats
                    .jitter_buffer_target_ms
                    .store(jitter_buffer.target_ms() as usize, Ordering::Relaxed);
            }
            let js = jitter_buffer.drain_stats();
            if js.fec > 0 {
                stats.fec_recoveries.fetch_add(js.fec, Ordering::Relaxed);
            }
            if js.plc > 0 {
                stats.plc_frames.fetch_add(js.plc, Ordering::Relaxed);
            }
            if js.lost > 0 {
                stats.packets_lost.fetch_add(js.lost, Ordering::Relaxed);
            }
            if js.late > 0 {
                stats.packets_late.fetch_add(js.late, Ordering::Relaxed);
            }
            if js.red > 0 {
                stats.red_recoveries.fetch_add(js.red, Ordering::Relaxed);
            }
            if js.drift_windows > 0 {
                stats
                    .drift_windows
                    .fetch_add(js.drift_windows, Ordering::Relaxed);
                stats.drift_on.fetch_add(js.drift_on, Ordering::Relaxed);
            }
            let mut ticks = 0;
            while next_tick <= now && ticks < MAX_CATCH_UP_TICKS {
                jitter_buffer.adapt();
                next_tick += ADAPT_TICK;
                ticks += 1;
            }
            if next_tick <= now {
                // A longer stall (no callbacks): restart the cadence
                // rather than replay it.
                next_tick = now + ADAPT_TICK;
            }
        }

        // Nothing to play and nothing coming: rest. The device plays the
        // ring out and then silence without waking us; a packet, a
        // chime, a stream's sound or a stop does. What arrived as
        // we decided is looked at once more, after the flag is up.
        let rest =
            streams_idle() && playing.is_none() && loopback.is_empty() && jitter_buffer.is_quiet();
        if rest != resting {
            wake_rx.set_resting(rest);
            resting = rest;
        }
        if resting && (!packet_rx.is_empty() || !sound_rx.is_empty() || !streams_idle()) {
            continue;
        }

        // Wait for the device to consume audio: its callback rings the
        // latch after every drain, and a stop rings it too. Resting, a
        // longer wait: a microphone test's first frame, which nothing
        // rings for, is picked up by it.
        let wait = if resting {
            RESTING_WAIT
        } else {
            crate::platform::LATCH_SAFETY_WAIT
        };
        if !wake_rx.wait(wait) {
            break;
        }
    }

    debug!("Output worker stopped");
}

/// How far ahead of the device the worker keeps the ring, for a given
/// playback callback size. Pure arithmetic, tested below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cushion {
    /// Ring fill target, device frames.
    target_fill: usize,
    /// Hops one refill pass may produce (enough to refill a whole
    /// callback in one wake, plus one).
    max_hops: usize,
    /// One callback in 48 kHz samples — the jitter buffer's pull burst.
    burst_48k: usize,
}

impl Cushion {
    /// `callback` in device frames (0 = unknown: the desktop default).
    fn for_callback(callback: usize, device_rate: u32, high_wm: usize) -> Self {
        let rate = device_rate as usize;
        let base = rate * BASE_FILL_MS / 1000;
        let with_margin = callback + rate * REFILL_MARGIN_MS / 1000;
        let target_fill = base.max(with_margin).min(high_wm);
        let target_48k = target_fill * OPUS_SAMPLE_RATE as usize / rate.max(1);
        Self {
            target_fill,
            max_hops: (target_48k.div_ceil(HOP) + 1).max(6),
            burst_48k: callback * OPUS_SAMPLE_RATE as usize / rate.max(1),
        }
    }
}

/// The ring between the worker and the device: 200 ms at the device
/// rate, mono, never under 9600 samples.
fn ring_size_for(sample_rate: u32) -> usize {
    (sample_rate as usize * 200 / 1000).max(9600)
}

/// cpal's device for `device_name` (`None` = the default) and the
/// config it opens at (48 kHz when it can, [`crate::device`]).
fn open_cpal(
    device_name: Option<&str>,
) -> Result<(Device, SupportedStreamConfig), Box<dyn std::error::Error>> {
    let host = cpal::default_host();
    let device = if let Some(name) = device_name {
        host.output_devices()?
            .find(|d| crate::device_name(d).as_deref() == Some(name))
            .ok_or_else(|| format!("Output device '{name}' not found"))?
    } else {
        host.default_output_device()
            .ok_or("No default output device available")?
    };
    let config = crate::device::preferred_output_config(&device)
        .map_err(|e| format!("Failed to get output config: {e}"))?;
    info!(
        "Output device: {} @ {}Hz, {}ch, {:?}",
        crate::device_name(&device).unwrap_or_else(|| "Unknown".into()),
        config.sample_rate(),
        config.channels(),
        config.sample_format(),
    );
    Ok((device, config))
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        self.should_stop.store(true, Ordering::Relaxed);
        if let Some(ring) = &self.stop_ring {
            ring.ring();
        }
        // Drop the cpal stream FIRST — stops platform audio callbacks so
        // they can't deadlock pulling from the ring buffer while the
        // worker thread is being joined.
        self.stream.take();
        #[cfg(windows)]
        self.native.take();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.native_voice.take();
        // The latch is dead now (see `AudioInput`'s drop).
        self.stop_ring.take();
        if let Some(thread) = self.worker_thread.take() {
            let _ = thread.join();
        }
    }
}

/// The native render stream would not open and the warning was given;
/// it is said again once one has opened.
#[cfg(windows)]
static RENDER_FALLBACK_SAID: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;

    const HIGH_WM: usize = 9600 * 85 / 100;

    #[test]
    fn desktop_periods_keep_the_old_cushion() {
        // Unknown, 10 ms and a hair over: 20 ms, six hops, as before.
        for cb in [0, 480] {
            let c = Cushion::for_callback(cb, 48_000, HIGH_WM);
            assert_eq!(c.target_fill, 960, "callback {cb}");
            assert_eq!(c.max_hops, 6);
        }
        assert_eq!(Cushion::for_callback(512, 48_000, HIGH_WM).target_fill, 992);
    }

    #[test]
    fn large_callbacks_get_one_callback_plus_margin() {
        // Android AAudio, normal mode: 40 ms callbacks.
        let c = Cushion::for_callback(1920, 48_000, HIGH_WM);
        assert_eq!(c.target_fill, 1920 + 480);
        assert!(
            c.max_hops * HOP >= 1920,
            "one pass refills a whole callback"
        );
        assert_eq!(c.burst_48k, 1920);
        // 44.1 kHz device: burst converted to the jitter buffer's rate.
        let c = Cushion::for_callback(1764, 44_100, HIGH_WM);
        assert_eq!(c.burst_48k, 1920);
    }

    #[test]
    fn never_past_the_high_watermark() {
        let c = Cushion::for_callback(48_000, 48_000, HIGH_WM);
        assert_eq!(c.target_fill, HIGH_WM);
    }

    /// A worker on the call path with no device behind it: the test
    /// drains the ring and rings for it.
    struct Bench {
        bus: &'static MixBus,
        ring: Consumer<f32>,
        doorbell: Ring,
        should_stop: Arc<AtomicBool>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl Bench {
        fn start() -> Self {
            // The process's bus belongs to the engine under test elsewhere.
            let bus: &'static MixBus = Box::leak(Box::new(MixBus::new()));
            let (ring_producer, ring) = RingBuffer::new(9600);
            let (_packets, packet_rx) = crossbeam_channel::bounded(8);
            let (_loopback, loopback_rx) = crossbeam_channel::bounded(8);
            let (_sounds, sound_rx) = crossbeam_channel::bounded(8);
            let (doorbell, wake_rx) = crate::latch::latch();
            let should_stop = Arc::new(AtomicBool::new(false));
            let parts = WorkerParts {
                ring_producer,
                packet_rx,
                loopback_rx,
                sound_rx,
                sounds: Arc::new(SoundBank::new()),
                wake_rx,
                callback_frames: Arc::new(AtomicUsize::new(0)),
                peers: Arc::new(PeerTable::default()),
                stats: Arc::new(AudioStats::new()),
                should_stop: should_stop.clone(),
                ring_capacity: 9600,
                device_sample_rate: OPUS_SAMPLE_RATE,
                output_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
                deafened: Arc::new(AtomicBool::new(false)),
                streams: Some((bus, doorbell.clone())),
            };
            Self {
                bus,
                ring,
                doorbell,
                should_stop,
                worker: Some(thread::spawn(move || worker_loop(parts))),
            }
        }

        /// One device callback's worth: take what is queued, ring as the
        /// callback does. Whether any of it was sound.
        fn callback(&mut self) -> bool {
            let queued = self.ring.slots();
            let chunk = self.ring.read_chunk(queued).expect("just counted");
            let (first, second) = chunk.as_slices();
            let sound = first.iter().chain(second).any(|s| s.abs() > 1e-3);
            chunk.commit_all();
            self.doorbell.gated().ring();
            sound
        }

        /// Callbacks until `done`, or a panic after five seconds.
        fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> Duration {
            let started = Instant::now();
            while !done(self) {
                assert!(started.elapsed() < Duration::from_secs(5), "{what}");
                thread::sleep(Duration::from_millis(1));
            }
            started.elapsed()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.should_stop.store(true, Ordering::Relaxed);
            self.doorbell.ring();
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    /// On a phone's call path the worker rests while no stream plays, and
    /// a stream's first cushion wakes it: at once, not at the resting
    /// wait's end.
    #[test]
    fn the_worker_rests_between_streams_and_hears_every_one_start() {
        let mut bench = Bench::start();
        bench.until("never rested, no stream", |b| {
            b.callback();
            b.doorbell.resting()
        });
        let bus = bench.bus;
        let mut source = bus.source();
        // Open but silent: it still rests.
        thread::sleep(Duration::from_millis(50));
        assert!(
            bench.doorbell.resting(),
            "an open, silent stream kept it up"
        );

        for round in 0..60u32 {
            // 100 ms: exactly the cushion a source waits for. Every other
            // round the worker is caught on its way to rest.
            if round % 2 == 0 {
                bench.until("never rested again", |b| {
                    b.callback();
                    b.doorbell.resting()
                });
            }
            for _ in 0..10 {
                source.push(&[0.25; 480]);
                if round % 3 == 0 {
                    thread::yield_now();
                }
            }
            let took = bench.until("the stream was never heard", Bench::callback);
            assert!(
                took < RESTING_WAIT / 2,
                "round {round}: heard {took:?} after its push"
            );
            bench.until("the stream never ran dry", |b| {
                b.callback();
                b.bus.is_idle()
            });
        }
    }

    /// The push that lands after the worker found the bus idle and before
    /// its flag is up rings nothing. The worker looks once more, and hears
    /// it at once.
    #[test]
    fn a_push_as_the_worker_goes_to_rest_is_not_lost() {
        let mut bench = Bench::start();
        let bus = bench.bus;
        let mut source = bus.source();
        // Playing, so that the next idle look is the one before a rest.
        source.push(&vec![0.25; 4_800]);
        bench.until("the stream was never heard", Bench::callback);
        assert!(!bench.doorbell.resting());
        let (pushed_tx, pushed) = crossbeam_channel::bounded(1);
        let doorbell = bench.doorbell.clone();
        *bus.after_idle.lock().unwrap() = Some(Box::new(move || {
            let resting = doorbell.resting();
            source.push(&vec![0.25; 4_800]);
            let _ = pushed_tx.send((source, resting, Instant::now()));
        }));
        let mut caught = None;
        bench.until("the worker never looked for a rest", |b| {
            b.callback();
            caught = pushed.try_recv().ok();
            caught.is_some()
        });
        let (_source, resting, at) = caught.expect("just seen");
        assert!(!resting, "the push came before the flag");
        bench.until("the push was never heard", Bench::callback);
        let took = at.elapsed();
        assert!(took < RESTING_WAIT / 2, "heard {took:?} after the push");
    }
}
