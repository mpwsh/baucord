//! Voice channel recording (1.5): the thread that turns relayed voice
//! into a WAV, and the tick's handle to it.
//!
//! The tick only copies packets: the relay hands each one forwarded in
//! a recording channel to [`Recorder::packet`] (a `Bytes` clone and a
//! `try_send` on a bounded queue). This thread decodes, mixes
//! ([`mix::Mixer`]), writes the spool file ([`wav::WavWriter`]), and at
//! the end hashes it and moves it into the blob store. The thread is
//! started by the first recording and blocks on its queues: an idle one
//! never wakes. A full packet queue drops and counts — voice is never
//! delayed for a recording.
//!
//! A recording opened with `transcribe` (1.6.0, feature `transcribe`)
//! also hands each speaker's decoded audio to the transcriber thread
//! ([`transcribe`]), which this thread starts with the first one; its
//! queue is unbounded, so a transcript is late rather than incomplete.

pub mod mix;
#[cfg(feature = "transcribe")]
pub mod transcribe;
pub mod transcript;
pub mod wav;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, select_biased, unbounded, Receiver, Sender, TrySendError};
use log::{info, warn};
use protocol::{Bytes, ClientId};

use crate::config::Speech;

/// Packets waiting for the thread at most; past it they are dropped.
pub const PACKET_QUEUE: usize = 8_192;

/// Where a recording's spool lives while it runs.
#[must_use]
pub fn spool_path(spool: &Path, rec_id: u64) -> PathBuf {
    spool.join(format!("{rec_id}.wav.part"))
}

/// What a transcript needs from the tick at the end (1.6.0): who was
/// there by name, and where its files go.
#[derive(Debug, Clone)]
pub struct TranscriptOrder {
    pub about: transcript::About,
    pub speakers: Vec<transcript::Speaker>,
    /// The blob store, and the spool the files are written in first.
    pub blobs: PathBuf,
    pub spool: PathBuf,
    /// The files' name without the extension: the recording's.
    pub stem: String,
}

enum Control {
    Open {
        rec_id: u64,
        path: PathBuf,
        rate: u32,
        start: Instant,
        /// What its transcript is made with; `None`: no transcript.
        transcribe: Option<Speech>,
    },
    /// The end: write what is left, then (with `blobs`) hash the file
    /// and move it into the blob store; without, only patch its header
    /// (a shutdown: the next start finishes it).
    Close {
        rec_id: u64,
        end: Instant,
        blobs: Option<PathBuf>,
        transcript: Option<Box<TranscriptOrder>>,
    },
}

struct Packet {
    rec_id: u64,
    sender: ClientId,
    at: Instant,
    bytes: Bytes,
}

/// What the thread tells the tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecEvent {
    /// The file is in the blob store.
    Finished {
        rec_id: u64,
        blob_id: [u8; 32],
        size: u64,
        duration_ms: u64,
    },
    /// The file was closed where it was (a shutdown).
    Parked { rec_id: u64 },
    /// Writing failed: the disk is full, or the WAV reached its 4 GiB
    /// limit. The tick ends the recording; what was written is kept.
    WriteFailed { rec_id: u64, error: String },
    /// Nothing could be made of it.
    Failed { rec_id: u64, error: String },
    /// Its transcript is in the blob store (1.6.0).
    Transcript {
        rec_id: u64,
        files: Vec<protocol::recording::TranscriptFile>,
    },
}

/// The tick's handle. Every method returns at once.
pub struct Recorder {
    control: Option<Sender<Control>>,
    packets: Option<Sender<Packet>>,
    events: Receiver<RecEvent>,
    events_tx: Sender<RecEvent>,
    handle: Option<JoinHandle<()>>,
    /// Packets dropped because the queue was full.
    pub dropped: u64,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    #[must_use]
    pub fn new() -> Self {
        let (events_tx, events) = unbounded();
        Self {
            control: None,
            packets: None,
            events,
            events_tx,
            handle: None,
            dropped: 0,
        }
    }

    fn ensure_thread(&mut self) {
        if self.control.is_some() {
            return;
        }
        let (control_tx, control_rx) = unbounded();
        let (packets_tx, packets_rx) = bounded(PACKET_QUEUE);
        let events = self.events_tx.clone();
        match std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || run(&control_rx, &packets_rx, &events))
        {
            Ok(handle) => {
                self.handle = Some(handle);
                self.control = Some(control_tx);
                self.packets = Some(packets_tx);
            }
            Err(e) => warn!("the recorder thread did not start: {e}"),
        }
    }

    /// Begin a recording spooled at `path`; with `transcribe`, its
    /// speakers go to the transcriber too, to be heard by that model.
    pub fn open(
        &mut self,
        rec_id: u64,
        path: PathBuf,
        rate: u32,
        start: Instant,
        transcribe: Option<Speech>,
    ) {
        self.ensure_thread();
        let sent = self.control.as_ref().is_some_and(|c| {
            c.send(Control::Open {
                rec_id,
                path,
                rate,
                start,
                transcribe,
            })
            .is_ok()
        });
        if !sent {
            let _ = self.events_tx.send(RecEvent::Failed {
                rec_id,
                error: "the recorder thread is not running".into(),
            });
        }
    }

    /// One relayed voice packet of a recording.
    pub fn packet(&mut self, rec_id: u64, sender: ClientId, at: Instant, bytes: Bytes) {
        let Some(tx) = &self.packets else {
            return;
        };
        match tx.try_send(Packet {
            rec_id,
            sender,
            at,
            bytes,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => self.dropped += 1,
        }
    }

    /// End a recording at `end`; with `blobs`, finish its file into
    /// that blob store; with `transcript`, write its transcript (a
    /// recording opened with `transcribe`).
    pub fn close(
        &mut self,
        rec_id: u64,
        end: Instant,
        blobs: Option<PathBuf>,
        transcript: Option<TranscriptOrder>,
    ) {
        if let Some(c) = &self.control {
            let _ = c.send(Control::Close {
                rec_id,
                end,
                blobs,
                transcript: transcript.map(Box::new),
            });
        }
    }

    /// What the thread has said since the last call.
    pub fn poll(&mut self) -> Vec<RecEvent> {
        self.events.try_iter().collect()
    }

    /// Whether the thread runs.
    #[must_use]
    pub fn running(&self) -> bool {
        self.handle.is_some()
    }

    /// Stop the thread once what is queued is written, waiting at most
    /// `budget`. Recordings still open are parked: their spool's header
    /// is patched and the next start finishes them.
    pub fn shutdown(&mut self, budget: Duration) -> Vec<RecEvent> {
        self.control = None;
        self.packets = None;
        let deadline = Instant::now() + budget;
        if let Some(handle) = self.handle.take() {
            while !handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                warn!("the recorder did not finish within {budget:?}; its spools are repaired at the next start");
            }
        }
        self.poll()
    }
}

struct Open {
    mixer: mix::Mixer,
    /// Its speakers go to the transcriber.
    transcribed: bool,
    writer: Option<wav::WavWriter>,
    path: PathBuf,
    rate: u32,
    start: Instant,
    since_flush: u64,
    failed: bool,
}

impl Open {
    fn pos(&self, at: Instant) -> u64 {
        let ns = at.saturating_duration_since(self.start).as_nanos();
        u64::try_from(ns * u128::from(self.rate) / 1_000_000_000).unwrap_or(u64::MAX)
    }

    fn write(&mut self, out: &[i16], rec_id: u64, events: &Sender<RecEvent>) {
        if out.is_empty() || self.failed {
            return;
        }
        let Some(w) = self.writer.as_mut() else {
            return;
        };
        let result = w.write(out).and_then(|()| {
            self.since_flush += out.len() as u64;
            // A crash loses at most five seconds.
            if self.since_flush >= u64::from(self.rate) * 5 {
                self.since_flush = 0;
                w.flush()
            } else {
                Ok(())
            }
        });
        if let Err(e) = result {
            self.failed = true;
            let _ = events.send(RecEvent::WriteFailed {
                rec_id,
                error: e.to_string(),
            });
        }
    }
}

/// The transcriber, started with the first transcribed recording; a
/// stand-in that transcribes nothing without the `transcribe` feature.
#[derive(Default)]
struct Scribe {
    #[cfg(feature = "transcribe")]
    handle: Option<transcribe::Handle>,
}

impl Scribe {
    /// A recording to transcribe; whether it will be. What the
    /// transcriber finishes is said on `events`.
    #[cfg_attr(not(feature = "transcribe"), allow(clippy::unused_self))]
    fn open(&mut self, rec_id: u64, rate: u32, speech: Speech, events: &Sender<RecEvent>) -> bool {
        #[cfg(feature = "transcribe")]
        {
            if self.handle.is_none() {
                self.handle = transcribe::Handle::start(events.clone());
            }
            if let Some(h) = &self.handle {
                h.open(rec_id, rate, speech);
                return true;
            }
            false
        }
        #[cfg(not(feature = "transcribe"))]
        {
            let _ = (rec_id, rate, speech, events);
            warn!("recording {rec_id}: no transcript: this server was built without transcription");
            false
        }
    }

    /// What the mixer kept apart for it.
    fn audio(&self, rec_id: u64, tapped: Vec<(ClientId, u64, Vec<i16>)>) {
        #[cfg(feature = "transcribe")]
        if let Some(h) = &self.handle {
            for (speaker, pos, samples) in tapped {
                h.audio(rec_id, speaker, pos, samples);
            }
        }
        #[cfg(not(feature = "transcribe"))]
        let _ = (self, rec_id, tapped);
    }

    /// The end: written per `order`, or dropped.
    fn close(&self, rec_id: u64, order: Option<TranscriptOrder>) {
        #[cfg(feature = "transcribe")]
        if let Some(h) = &self.handle {
            h.close(
                rec_id,
                order.map(|o| transcribe::Closing {
                    about: o.about,
                    speakers: o.speakers,
                    blobs: o.blobs,
                    spool: o.spool,
                    stem: o.stem,
                }),
            );
        }
        #[cfg(not(feature = "transcribe"))]
        let _ = (self, rec_id, order);
    }
}

fn run(control: &Receiver<Control>, packets: &Receiver<Packet>, events: &Sender<RecEvent>) {
    let mut open: HashMap<u64, Open> = HashMap::new();
    let mut out: Vec<i16> = Vec::with_capacity(48_000);
    let mut scribe = Scribe::default();
    loop {
        select_biased! {
            recv(control) -> msg => match msg {
                Ok(Control::Open { rec_id, path, rate, start, transcribe }) => {
                    let writer = match wav::WavWriter::create(&path, rate) {
                        Ok(w) => Some(w),
                        Err(e) => {
                            let _ = events.send(RecEvent::Failed { rec_id, error: e.to_string() });
                            None
                        }
                    };
                    if writer.is_some() {
                        let transcribed = transcribe
                            .is_some_and(|speech| scribe.open(rec_id, rate, speech, events));
                        let mixer = mix::Mixer::new(rate);
                        open.insert(rec_id, Open {
                            mixer: if transcribed { mixer.tap() } else { mixer },
                            transcribed,
                            writer,
                            path,
                            rate,
                            start,
                            since_flush: 0,
                            failed: false,
                        });
                    }
                }
                Ok(Control::Close { rec_id, end, blobs, transcript }) => {
                    // The packets queued before the close are its last.
                    for p in packets.try_iter() {
                        feed(&mut open, &p, &mut out, events, &scribe);
                    }
                    if let Some(rec) = open.remove(&rec_id) {
                        let order = transcript.map(|t| *t);
                        close(rec_id, rec, end, blobs.as_deref(), &mut out, events, &scribe, order);
                    }
                }
                Err(_) => break,
            },
            recv(packets) -> p => match p {
                Ok(p) => feed(&mut open, &p, &mut out, events, &scribe),
                Err(_) => break,
            },
        }
    }
    // Shut down: park whatever is open (a transcript is dropped).
    for p in packets.try_iter() {
        feed(&mut open, &p, &mut out, events, &scribe);
    }
    for (rec_id, rec) in open.drain() {
        let end = Instant::now();
        close(rec_id, rec, end, None, &mut out, events, &scribe, None);
    }
}

fn feed(
    open: &mut HashMap<u64, Open>,
    p: &Packet,
    out: &mut Vec<i16>,
    events: &Sender<RecEvent>,
    scribe: &Scribe,
) {
    let Some(rec) = open.get_mut(&p.rec_id) else {
        return;
    };
    let pos = rec.pos(p.at);
    // Nobody was heard for a while: the silence goes to the file a
    // second at a time before the packet is placed, never through
    // memory whole (`Mixer::silence_before`).
    if let Some(upto) = rec.mixer.silence_before(pos) {
        loop {
            out.clear();
            if !rec.mixer.drain_step(upto, out) {
                break;
            }
            rec.write(out, p.rec_id, events);
        }
    }
    rec.mixer.push(p.sender, pos, &p.bytes);
    if rec.transcribed {
        scribe.audio(p.rec_id, rec.mixer.take_tapped());
    }
    out.clear();
    rec.mixer.drain_ready(out);
    rec.write(out, p.rec_id, events);
}

#[allow(clippy::too_many_arguments)]
fn close(
    rec_id: u64,
    mut rec: Open,
    end: Instant,
    blobs: Option<&Path>,
    out: &mut Vec<i16>,
    events: &Sender<RecEvent>,
    scribe: &Scribe,
    transcript: Option<TranscriptOrder>,
) {
    let end_pos = rec.pos(end).max(rec.mixer.written());
    // The tail a second at a time: a room that fell silent before the
    // recording ended is not built in memory either.
    rec.mixer.release_all();
    loop {
        out.clear();
        if !rec.mixer.drain_step(end_pos, out) {
            break;
        }
        rec.write(out, rec_id, events);
    }
    out.clear();
    rec.mixer.finish(end_pos, out);
    rec.write(out, rec_id, events);
    if rec.transcribed {
        // Its last audio, then the end: written only when the file is
        // finished, not parked.
        scribe.audio(rec_id, rec.mixer.take_tapped());
        scribe.close(rec_id, transcript.filter(|_| blobs.is_some()));
    }
    let stats = rec.mixer.stats;
    let Some(writer) = rec.writer.take() else {
        return;
    };
    let samples = writer.samples();
    let size = match writer.finish() {
        Ok(size) => size,
        Err(e) => {
            let _ = events.send(RecEvent::Failed {
                rec_id,
                error: e.to_string(),
            });
            return;
        }
    };
    let duration_ms = samples * 1000 / u64::from(rec.rate.max(1));
    info!(
        "recording {rec_id}: {} packets mixed, {} repaired from RED, {} from FEC, {} concealed, \
         {} lost, {} too late; {size} bytes",
        stats.packets,
        stats.repaired_red,
        stats.repaired_fec,
        stats.concealed,
        stats.lost,
        stats.too_late
    );
    let Some(blobs) = blobs else {
        let _ = events.send(RecEvent::Parked { rec_id });
        return;
    };
    match wav::move_to_blobs(&rec.path, blobs) {
        Ok((blob_id, size)) => {
            let _ = events.send(RecEvent::Finished {
                rec_id,
                blob_id,
                size,
                duration_ms,
            });
        }
        Err(e) => {
            let _ = events.send(RecEvent::Failed {
                rec_id,
                error: e.to_string(),
            });
        }
    }
}
