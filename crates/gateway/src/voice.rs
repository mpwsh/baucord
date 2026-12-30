//! The voice sink: PCM from the bot, Opus to the room, one 20 ms frame
//! every 20 ms. The bot pushes audio as fast as it likes (a decoder's
//! output, a file); the pacer here keeps a short queue and sends one
//! frame per slot, the way the audio engine's capture clock does for a
//! microphone, so every listener's jitter buffer sees a steady stream.
//!
//! Mono, 48 kHz, `Application::Audio` (music, not voice), 64 kbit/s
//! by default: a 20 ms frame is ~160 bytes, under the wire's 512-byte
//! frame cap with room for the encoder's peaks. The speaking light
//! goes on with the first frame and off a moment after the last.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};
use log::{info, warn};

use crate::net::{Command, Link};
use crate::session::{VOICE_FRAME, VOICE_FRAME_SAMPLES};

/// Samples per frame (20 ms at 48 kHz).
pub const FRAME_SAMPLES: usize = VOICE_FRAME_SAMPLES as usize;
/// Audio queued ahead of the clock before the bot's socket is made to
/// wait: ten seconds of frames.
pub const QUEUE_FRAMES: usize = 500;
/// Silence for this long turns the speaking light off.
const SPEAKING_HOLD: Duration = Duration::from_millis(200);
/// A pacer that fell this far behind its clock (the thread was not
/// scheduled) restarts the clock instead of bursting frames.
const CATCH_UP: Duration = Duration::from_millis(100);
/// The bitrates a bot may ask for; a 20 ms frame at the top is ~320
/// bytes, inside the wire's cap.
pub const KBPS_RANGE: std::ops::RangeInclusive<u32> = 16..=128;

/// One frame of samples on its way to the pacer, stamped with its
/// [`Feeder`]'s generation: a stop bumps the generation, and every
/// frame still queued from before is dropped on sight — so a stop
/// takes effect now, not after the ten seconds already queued play.
/// Each bot has its own, shared by every handle on it
/// ([`Feeder::handle`]): one bot's stop leaves another's frames playing.
#[derive(Debug)]
pub struct PcmChunk {
    generation: u32,
    of: Arc<AtomicU32>,
    samples: Vec<f32>,
}

impl PcmChunk {
    /// Not stopped since it was fed.
    fn live(&self) -> bool {
        self.of.load(Ordering::Relaxed) == self.generation
    }
}

/// The sink's input side: slices any run of samples into frames,
/// waits when ten seconds are queued (the bot's back-pressure), and
/// stops what is queued.
pub struct Feeder {
    tx: Sender<PcmChunk>,
    generation: Arc<AtomicU32>,
    /// Frames fed and not yet played (or dropped by a stop).
    pending: Arc<AtomicUsize>,
    /// Samples not queued yet: less than a frame of them, or whatever
    /// [`Self::offer`] found no room for.
    carry: VecDeque<f32>,
    /// The generation `carry` was fed under: another handle's stop drops
    /// it too.
    carried: u32,
}

impl Feeder {
    /// The feeder and the pacer's input, made together.
    #[must_use]
    pub fn pair() -> (Self, Pacer) {
        let (tx, rx) = crossbeam_channel::bounded(QUEUE_FRAMES);
        let pending = Arc::new(AtomicUsize::new(0));
        (
            Self {
                tx,
                generation: Arc::new(AtomicU32::new(0)),
                pending: Arc::clone(&pending),
                carry: VecDeque::new(),
                carried: 0,
            },
            Pacer { rx, pending },
        )
    }

    /// Queue samples (f32, 48 kHz, mono), whole frames at a time; the
    /// rest waits for the next call. Blocks while the queue is full.
    /// `false` once the pacer is gone.
    pub fn feed(&mut self, samples: &[f32]) -> bool {
        self.keep(samples);
        while self.waiting() {
            let frame = self.take_frame();
            if self.tx.send(frame).is_err() {
                self.pending.fetch_sub(1, Ordering::Relaxed);
                self.carry.clear();
                return false;
            }
        }
        true
    }

    /// [`Self::feed`] for a thread that has other work: never blocks.
    /// Whole frames the queue has no room for stay here
    /// ([`Self::waiting`]), and the caller feeds no more until they are
    /// gone: it waits for room on [`Self::queue`] with
    /// [`Self::take_frame`], then calls [`Self::flush`].
    pub(crate) fn offer(&mut self, samples: &[f32]) {
        self.keep(samples);
        self.flush();
    }

    /// Samples behind what is left of the last ones, unless a stop came
    /// between the two.
    fn keep(&mut self, samples: &[f32]) {
        let generation = self.generation.load(Ordering::Relaxed);
        if generation != self.carried {
            self.carry.clear();
            self.carried = generation;
        }
        self.carry.extend(samples);
    }

    /// Queue what waits here, as far as there is room.
    pub(crate) fn flush(&mut self) {
        while self.waiting() {
            let frame = self.take_frame();
            let Err(e) = self.tx.try_send(frame) else {
                continue;
            };
            self.pending.fetch_sub(1, Ordering::Relaxed);
            match e {
                TrySendError::Full(frame) => {
                    for sample in frame.samples.into_iter().rev() {
                        self.carry.push_front(sample);
                    }
                }
                TrySendError::Disconnected(_) => self.carry.clear(),
            }
            return;
        }
    }

    /// A whole frame waits here for room in the queue.
    pub(crate) fn waiting(&self) -> bool {
        self.carry.len() >= FRAME_SAMPLES
    }

    /// The next frame that waits here, on its way to the queue.
    pub(crate) fn take_frame(&mut self) -> PcmChunk {
        self.pending.fetch_add(1, Ordering::Relaxed);
        let whole = FRAME_SAMPLES.min(self.carry.len());
        PcmChunk {
            // What it was fed under, not what it is now: a stop while a
            // feeder waits for room drops the rest of what it was given.
            generation: self.carried,
            of: Arc::clone(&self.generation),
            samples: self.carry.drain(..whole).collect(),
        }
    }

    /// The queue itself, for a `select!` that waits for room in it.
    pub(crate) fn queue(&self) -> Sender<PcmChunk> {
        self.tx.clone()
    }

    /// Drop everything queued through this feeder and its other handles,
    /// the partial frame included.
    pub fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.carry.clear();
    }

    /// Frames fed and not yet played: how far ahead of the room the
    /// feeders are, in 20 ms frames. Zero once the last frame went
    /// out — or the moment after a stop.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::Relaxed)
    }

    /// Another feeder on the same sink (one per bot connection), with
    /// a generation of its own.
    #[must_use]
    pub fn another(&self) -> Self {
        Self {
            generation: Arc::new(AtomicU32::new(0)),
            carried: 0,
            ..self.handle()
        }
    }

    /// Another handle on this feeder, for another thread of the same
    /// bot: a stop through either drops what both queued.
    #[must_use]
    pub fn handle(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            generation: Arc::clone(&self.generation),
            pending: Arc::clone(&self.pending),
            carry: VecDeque::new(),
            carried: self.generation.load(Ordering::Relaxed),
        }
    }
}

/// The pacer's input side.
pub struct Pacer {
    rx: Receiver<PcmChunk>,
    pending: Arc<AtomicUsize>,
}

impl Pacer {
    /// Frames fed and not yet taken (the tests look).
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.rx.len()
    }

    /// Take one frame off the queue; `false` if none came in time.
    #[cfg(test)]
    pub(crate) fn play_one(&self, within: Duration) -> bool {
        self.rx.recv_timeout(within).is_ok()
    }
}

/// Run the pacer until every feeder is gone.
pub fn run(pacer: &Pacer, link: &Link, kbps: u32) {
    let pcm = &pacer.rx;
    let mut encoder =
        match opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::Audio) {
            Ok(encoder) => encoder,
            Err(e) => {
                warn!("no Opus encoder: {e}; voice is off");
                return;
            }
        };
    let kbps = kbps.clamp(*KBPS_RANGE.start(), *KBPS_RANGE.end());
    if let Err(e) = encoder.set_bitrate(opus::Bitrate::Bits(
        i32::try_from(kbps * 1000).unwrap_or(64_000),
    )) {
        warn!("could not set the Opus bitrate: {e}");
    }
    info!("voice: Opus {kbps} kbit/s, mono, 20 ms frames");
    let mut queue: VecDeque<PcmChunk> = VecDeque::new();
    let mut out = vec![0u8; protocol::VOICE_MAX_FRAME_SIZE];
    let mut speaking = false;
    let mut next = Instant::now();
    loop {
        let now = Instant::now();
        if queue.is_empty() {
            // Nothing to play: wait for audio, and after a moment of
            // silence turn the light off.
            let wait = if speaking {
                SPEAKING_HOLD
            } else {
                Duration::from_hours(1)
            };
            match pcm.recv_timeout(wait) {
                Ok(chunk) => {
                    take(&mut queue, chunk, pacer);
                    // The clock starts with the first frame of a run;
                    // a frame that lands while the last slot is still
                    // pending keeps the schedule (the queue is empty
                    // between two frames of a stream that arrives
                    // one chunk at a time).
                    if !queue.is_empty() {
                        next = next.max(Instant::now());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if speaking {
                        speaking = false;
                        link.send(Command::Speaking(false));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }
        if now < next {
            // The next frame is in hand: wait for its slot and take
            // nothing more meanwhile. Gathering here emptied the bounded
            // channel into the queue between every two slots, so a feeder
            // never waited and a bot's whole track sat in memory: 691 MB
            // an hour. The channel's ten seconds are the bound.
            std::thread::sleep(next - now);
            continue;
        }
        let Some(frame) = queue.pop_front() else {
            continue;
        };
        pacer.pending.fetch_sub(1, Ordering::Relaxed);
        if !frame.live() {
            // Stopped since it was queued: gone without taking a slot.
            continue;
        }
        match encoder.encode_float(&frame.samples, &mut out) {
            Ok(len) => {
                if !speaking {
                    speaking = true;
                    link.send(Command::Speaking(true));
                }
                link.send(Command::Voice(out[..len].to_vec()));
            }
            Err(e) => warn!("Opus encode failed: {e}"),
        }
        next += VOICE_FRAME;
        if now.saturating_duration_since(next) > CATCH_UP {
            next = now;
        }
    }
}

fn take(queue: &mut VecDeque<PcmChunk>, chunk: PcmChunk, pacer: &Pacer) {
    if !chunk.live() {
        // Stopped since it was fed: gone, and no longer pending.
        pacer.pending.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    if chunk.samples.len() == FRAME_SAMPLES {
        queue.push_back(chunk);
    } else {
        pacer.pending.fetch_sub(1, Ordering::Relaxed);
        warn!(
            "a {}-sample chunk is not a frame; dropped",
            chunk.samples.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames go out one per 20 ms however fast they come in, the
    /// light on with the first and off after the last.
    #[test]
    fn frames_are_paced_at_twenty_milliseconds() {
        let (link, commands, _waker) = crate::net::link().expect("a link");
        let (mut feeder, pacer) = Feeder::pair();
        let pacer = std::thread::spawn(move || run(&pacer, &link, 64));
        // Half a second of silence, pushed at once, in odd pieces.
        assert!(feeder.feed(&vec![0.0; FRAME_SAMPLES * 25 - 100]));
        assert!(feeder.feed(&[0.0; 100]));
        let started = Instant::now();
        let mut voice_at = Vec::new();
        let mut lights = Vec::new();
        while let Ok(command) = commands.recv_timeout(Duration::from_secs(2)) {
            match command {
                Command::Voice(_) => voice_at.push(started.elapsed()),
                Command::Speaking(on) => lights.push((started.elapsed(), on)),
                _ => {}
            }
            if lights.len() == 2 {
                break;
            }
        }
        assert_eq!(feeder.pending(), 0, "every frame was played");
        drop(feeder);
        pacer.join().expect("the pacer ends with its feeders");
        assert_eq!(voice_at.len(), 25, "every frame was sent");
        let span = voice_at[24].saturating_sub(voice_at[0]);
        assert!(
            span >= Duration::from_millis(400) && span <= Duration::from_millis(700),
            "25 frames took {span:?}, not ~480 ms"
        );
        assert!(lights[0].1, "the light went on first");
        assert!(!lights[1].1, "and off after the last frame");
        assert!(lights[1].0 >= voice_at[24] + SPEAKING_HOLD);
    }

    /// A bot that sends faster than the room plays waits once ten
    /// seconds are queued: the gateway never holds more.
    #[test]
    fn a_feeder_waits_once_the_queue_is_full() {
        let (link, _commands, _waker) = crate::net::link().expect("a link");
        let (mut feeder, pacer) = Feeder::pair();
        let probe = feeder.another();
        let pacer = std::thread::spawn(move || run(&pacer, &link, 64));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fed = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    feeder.feed(&[0.0; FRAME_SAMPLES]);
                }
                feeder.stop();
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        let pending = probe.pending();
        assert!(
            pending <= QUEUE_FRAMES + 2,
            "{pending} frames held: more than the channel's {QUEUE_FRAMES}"
        );
        // Told to end, the feeder stops what it queued and leaves.
        done.store(true, Ordering::Relaxed);
        fed.join().expect("the feeder ends once told");
        drop(probe);
        pacer.join().expect("the pacer ends with its feeders");
    }

    /// What the queue has no room for is kept, in order, and none of it
    /// counts as queued.
    #[test]
    fn an_offer_never_waits_and_keeps_what_did_not_fit() {
        let (mut feeder, pacer) = Feeder::pair();
        let samples: Vec<f32> = (0..QUEUE_FRAMES + 3)
            .flat_map(|frame| std::iter::repeat_n(frame as f32, FRAME_SAMPLES))
            .collect();
        feeder.offer(&samples);
        assert!(feeder.waiting());
        assert_eq!(feeder.pending(), QUEUE_FRAMES);
        let mut heard = Vec::new();
        while let Ok(chunk) = pacer.rx.try_recv() {
            heard.push(chunk.samples);
            feeder.flush();
        }
        assert!(!feeder.waiting());
        assert_eq!(heard.concat(), samples);
    }

    /// One bot's stop drops its own frames only.
    #[test]
    fn a_stop_leaves_another_bots_frames_queued() {
        let (mut first, pacer) = Feeder::pair();
        let mut second = first.another();
        first.feed(&[0.0; FRAME_SAMPLES]);
        second.feed(&[0.0; FRAME_SAMPLES]);
        first.stop();
        let mut queue = VecDeque::new();
        while let Ok(chunk) = pacer.rx.try_recv() {
            take(&mut queue, chunk, &pacer);
        }
        assert_eq!(
            queue.len(),
            1,
            "the second bot's frame was dropped with the first's"
        );
    }

    /// The player's thread feeds through one handle and the chat's stops
    /// through another.
    #[test]
    fn a_stop_through_one_handle_cuts_what_another_queued() {
        let (bot, pacer) = Feeder::pair();
        let mut feeder = bot.handle();
        let mut stopper = bot.handle();
        // Two frames and a bit, which the stop drops with them.
        feeder.feed(&[1.0; FRAME_SAMPLES * 2 + 10]);
        stopper.stop();
        feeder.feed(&[2.0; FRAME_SAMPLES]);
        let mut queue = VecDeque::new();
        while let Ok(chunk) = pacer.rx.try_recv() {
            take(&mut queue, chunk, &pacer);
        }
        assert_eq!(queue.len(), 1, "only what came after the stop");
        assert_eq!(queue[0].generation, 1, "fed after it");
        assert_eq!(bot.pending(), 1);
    }

    /// A stop while a feeder waits for room: the rest of what it was
    /// given goes too.
    #[test]
    fn a_stop_reaches_a_feeder_that_waits_for_room() {
        let (mut feeder, pacer) = Feeder::pair();
        let mut stopper = feeder.handle();
        feeder.offer(&vec![1.0; FRAME_SAMPLES * (QUEUE_FRAMES + 2)]);
        stopper.stop();
        let mut queue = VecDeque::new();
        while let Ok(chunk) = pacer.rx.try_recv() {
            take(&mut queue, chunk, &pacer);
            feeder.flush();
        }
        assert!(queue.is_empty());
        assert_eq!(feeder.pending(), 0);
    }
}
