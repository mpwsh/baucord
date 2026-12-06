//! The transcriber (1.6.0, feature `transcribe`): a recording's voices,
//! one speaker at a time, through ramble-core into a transcript.
//!
//! The recorder thread's mixer already decodes every speaker apart
//! (with RED/FEC repair and arrival-time placement); with the tap on it
//! hands each speaker's audio, where it was placed on the recording's
//! timeline, to this thread on an unbounded queue: nothing is ever
//! dropped, a busy evening only makes transcripts later. Here, per
//! speaker: 16 kHz ([`To16k`]), voice activity (Silero, smoothed), and
//! segments closed at a pause or near [`MAX_SEGMENT_SECS`] (at the
//! quietest moment before it); each segment goes through the speech
//! model ([`Transcriber`], one model for every speaker and recording,
//! `&mut`, so one at a time). Parakeet works out the language and gives
//! each word's time; Canary is told the language
//! (`recording.transcribe_language`) and gives no word times, so its
//! pieces are timed by the segment. When the recording closes, its pieces become a
//! [`Transcript`], written as `.json`, `.txt` and `.vtt` into the blob
//! store; the tick hears of them ([`RecEvent::Transcript`]), records
//! them and hands them to the recording's people.
//!
//! A speaker sends nothing while silent (the client stops at the end of
//! a talk spurt), so a gap in their audio is silence: up to
//! [`PAD_MS`] of it is fed as zeros (enough for the voice detector's
//! hangover to close the segment), and a longer one is skipped, noted as
//! a jump in the speaker's clock ([`Voice::jumps`]). Audio laid over
//! the end of what came before (the mixer moved the speaker's clock
//! back a frame, or a talk spurt arrived sooner than the last one) is
//! fed whole and noted as a jump back: the speaker's audio is one
//! stream, and none of it is left out of their transcript. Every time
//! is mapped back through those jumps, word by word, so a word's time
//! is where it was said whatever the padding.
//!
//! The models load with the first transcribed recording (downloaded
//! into `RAMBLE_MODELS_DIR` the first time: about 670 MB for Parakeet,
//! 1 GB for Canary) and go [`UNLOAD_AFTER`] after the last one closes.
//! A recording asking for the other model swaps them. A recording
//! parked at shutdown, or open when the server stops, has no
//! transcript.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use log::{debug, info, warn};
use protocol::recording::TranscriptFile;
use protocol::ClientId;
use ramble_core::segmenter::{best_vad, smoothed, Segment, Segmenter, To16k, RATE as STT_RATE};
use ramble_core::{models, Language, SpeechModel, Transcriber};

use super::transcript::{About, Piece, Speaker, Transcript};
use super::RecEvent;
use crate::config::Speech;

/// A speaker who never pauses for the voice detector's 0.75 s is cut
/// here, as Ramble's own app cuts (ramble-core's default). It was 12 s,
/// for lines that came every few seconds, but nothing reads them until
/// the recording ends; every cut is a word Parakeet may hear in halves,
/// and someone reading with only breaths between sentences was cut
/// every 12 s.
pub const MAX_SEGMENT_SECS: f32 = 30.0;
/// The longest gap in a speaker's audio fed as silence; past it the
/// rest is skipped. Over the voice detector's 0.75 s hangover, so the
/// open segment closes first.
pub const PAD_MS: u64 = 1_200;
/// The models go this long after the last transcribed recording.
pub const UNLOAD_AFTER: Duration = Duration::from_mins(5);

/// What a transcript needs that only the tick knows, at the end.
#[derive(Debug, Clone)]
pub struct Closing {
    pub about: About,
    pub speakers: Vec<Speaker>,
    /// The blob store the files go into.
    pub blobs: PathBuf,
    /// Where they are written first (the recordings' spool).
    pub spool: PathBuf,
    /// Their name, without the extension: the recording's.
    pub stem: String,
}

enum Job {
    Open {
        rec_id: u64,
        rate: u32,
        speech: Speech,
    },
    Audio {
        rec_id: u64,
        speaker: ClientId,
        pos: u64,
        samples: Vec<i16>,
    },
    /// The end; `None`: drop it (a shutdown).
    Close {
        rec_id: u64,
        closing: Option<Box<Closing>>,
    },
}

/// The recorder thread's handle. Every method returns at once.
pub struct Handle {
    tx: Sender<Job>,
}

impl Handle {
    /// Start the thread; what it finishes is said on `events`.
    #[must_use]
    pub fn start(events: Sender<RecEvent>) -> Option<Self> {
        let (tx, rx) = unbounded();
        match std::thread::Builder::new()
            .name("transcriber".into())
            .spawn(move || {
                // Below the tick: ONNX Runtime spreads a segment over
                // every core, and on a 2-vCPU host the relay shared
                // them at the same priority (P2-57). On Linux this sets
                // the calling thread's nice value, and the pools the
                // model makes later inherit it. The image, the one
                // build that transcribes, is Linux.
                #[cfg(target_os = "linux")]
                // SAFETY: a plain syscall on this thread; no pointers.
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                Worker {
                    model: None,
                    recs: HashMap::new(),
                    events,
                }
                .run(&rx);
            }) {
            Ok(_) => Some(Self { tx }),
            Err(e) => {
                warn!("the transcriber thread did not start: {e}");
                None
            }
        }
    }

    pub fn open(&self, rec_id: u64, rate: u32, speech: Speech) {
        let _ = self.tx.send(Job::Open {
            rec_id,
            rate,
            speech,
        });
    }

    pub fn audio(&self, rec_id: u64, speaker: ClientId, pos: u64, samples: Vec<i16>) {
        let _ = self.tx.send(Job::Audio {
            rec_id,
            speaker,
            pos,
            samples,
        });
    }

    pub fn close(&self, rec_id: u64, closing: Option<Closing>) {
        let _ = self.tx.send(Job::Close {
            rec_id,
            closing: closing.map(Box::new),
        });
    }
}

/// One speaker of one recording.
struct Voice {
    seg: Segmenter,
    to16: To16k,
    /// Recording-rate samples given to the resampler so far: where, in
    /// 16 kHz samples (`× 16 000 / rate`), a jump in the clock starts.
    taken: u64,
    /// The recording's timeline position the next audio continues from.
    next: u64,
    /// `(16 kHz sample, timeline position)`: from that sample on, the
    /// speaker's clock reads from that position. One at the start and
    /// one after each skipped gap.
    jumps: Vec<(u64, u64)>,
}

impl Voice {
    fn new(rate: u32, pos: u64) -> Option<Self> {
        let to16 = To16k::new(rate)
            .map_err(|e| warn!("transcriber: no resampler from {rate} Hz: {e}"))
            .ok()?;
        Some(Self {
            seg: Segmenter::new(smoothed(best_vad())).max_segment_secs(MAX_SEGMENT_SECS),
            to16,
            taken: 0,
            next: pos,
            jumps: vec![(0, pos)],
        })
    }

    /// Recording-rate audio through to the segmenter.
    fn push(&mut self, samples: &[f32]) -> Vec<Segment> {
        self.taken += samples.len() as u64;
        let out = self.to16.push(samples);
        self.seg.push(out)
    }

    /// Where the next audio starts, in 16 kHz samples.
    fn at16(&self, rate: u32) -> u64 {
        self.taken * u64::from(STT_RATE) / u64::from(rate.max(1))
    }

    /// The timeline position of 16 kHz sample `at`.
    fn place(&self, at: u64, rate: u32) -> u64 {
        let i = self.jumps.partition_point(|(s, _)| *s <= at).max(1) - 1;
        let (s, pos) = self.jumps[i];
        pos + (at - s.min(at)) * u64::from(rate) / u64::from(STT_RATE)
    }

    /// Audio placed at `pos`; what closed. All of it goes in: audio
    /// placed over the end of what came before is still this speaker's
    /// next audio (the clock moved back, not the voice), so it is fed
    /// whole and the clock noted. Skipping the overlap, as this did,
    /// cut the start of a phrase whenever a talk spurt arrived a little
    /// sooner than the one before it.
    fn feed(&mut self, rate: u32, pos: u64, samples: &[i16]) -> Vec<Segment> {
        let mut closed = Vec::new();
        if pos > self.next {
            let gap = pos - self.next;
            let pad = gap.min(PAD_MS * u64::from(rate) / 1000);
            closed.extend(self.push(&vec![0.0; usize::try_from(pad).unwrap_or(0)]));
            if gap > pad {
                self.jumps.push((self.at16(rate), pos));
            }
        } else if pos < self.next {
            self.jumps.push((self.at16(rate), pos));
        }
        let audio: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32_768.0).collect();
        closed.extend(self.push(&audio));
        self.next = pos + samples.len() as u64;
        closed
    }

    /// The end: what is left.
    fn finish(&mut self) -> Vec<Segment> {
        let rest = self.to16.flush();
        let mut closed = self.seg.push(&rest);
        closed.extend(self.seg.finish());
        closed
    }
}

/// One recording being transcribed.
struct Rec {
    rate: u32,
    /// What its model is told was spoken; `None` for one that detects it.
    language: Option<Language>,
    voices: HashMap<ClientId, Voice>,
    pieces: Vec<Piece>,
    /// The models did not load: its audio is let go.
    failed: bool,
    segments: u64,
    errors: u64,
    /// Seconds of speech transcribed, and the time it took.
    speech_secs: f64,
    busy: Duration,
}

struct Worker {
    model: Option<Transcriber>,
    recs: HashMap<u64, Rec>,
    events: Sender<RecEvent>,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Job>) {
        loop {
            let job = if self.recs.is_empty() && self.model.is_some() {
                match rx.recv_timeout(UNLOAD_AFTER) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        self.model = None;
                        info!("transcriber: speech model unloaded (idle)");
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                }
            };
            match job {
                Job::Open {
                    rec_id,
                    rate,
                    speech,
                } => {
                    let failed = !self.load(speech.model);
                    self.recs.insert(
                        rec_id,
                        Rec {
                            rate,
                            language: speech.language,
                            voices: HashMap::new(),
                            pieces: Vec::new(),
                            failed,
                            segments: 0,
                            errors: 0,
                            speech_secs: 0.0,
                            busy: Duration::ZERO,
                        },
                    );
                }
                Job::Audio {
                    rec_id,
                    speaker,
                    pos,
                    samples,
                } => self.audio(rec_id, speaker, pos, &samples),
                Job::Close { rec_id, closing } => self.close(rec_id, closing.map(|c| *c)),
            }
        }
    }

    /// `wanted`, downloaded if it is not on disk yet, and loaded; the
    /// other model, if loaded, goes first (one in memory at a time).
    fn load(&mut self, wanted: SpeechModel) -> bool {
        match &self.model {
            Some(m) if m.model() == wanted => return true,
            Some(m) => {
                info!("transcriber: {} unloaded for {wanted}", m.model());
                self.model = None;
            }
            None => {}
        }
        let started = Instant::now();
        let shown = Cell::new(u64::MAX);
        let progress = |what: &str, done: u64, total: u64| {
            let tenth = (done * 10).checked_div(total).unwrap_or(0);
            if shown.replace(tenth) != tenth {
                info!("transcriber: {what}: {}%", tenth * 10);
            }
        };
        let loaded = models::ensure_vad(&progress)
            .and_then(|()| models::ensure(wanted, &progress))
            .and_then(|()| Transcriber::load(wanted, &models::dir(wanted)));
        match loaded {
            Ok(model) => {
                info!(
                    "transcriber: {wanted} ready in {:.1?} (from {})",
                    started.elapsed(),
                    models::models_dir().display()
                );
                self.model = Some(model);
                true
            }
            Err(e) => {
                warn!(
                    "transcriber: the speech model is not available ({e}); this recording \
                     will have no transcript"
                );
                false
            }
        }
    }

    fn audio(&mut self, rec_id: u64, speaker: ClientId, pos: u64, samples: &[i16]) {
        let Some(rec) = self.recs.get_mut(&rec_id) else {
            return;
        };
        if rec.failed {
            return;
        }
        let rate = rec.rate;
        let voice = match rec.voices.entry(speaker) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let Some(voice) = Voice::new(rate, pos) else {
                    return;
                };
                v.insert(voice)
            }
        };
        let closed = voice.feed(rate, pos, samples);
        self.transcribe(rec_id, speaker, closed);
    }

    /// Each closed segment through the speech model, into its
    /// recording's pieces.
    fn transcribe(&mut self, rec_id: u64, speaker: ClientId, closed: Vec<Segment>) {
        let (Some(model), Some(rec)) = (self.model.as_mut(), self.recs.get_mut(&rec_id)) else {
            return;
        };
        let Some(voice) = rec.voices.get(&speaker) else {
            return;
        };
        let rate = rec.rate;
        let ms = |pos: u64| pos * 1000 / u64::from(rate.max(1));
        for seg in closed {
            rec.segments += 1;
            let started = Instant::now();
            let heard = match model.transcribe(&seg.samples, rec.language) {
                Ok(t) => t,
                Err(e) => {
                    rec.errors += 1;
                    warn!("transcriber: recording {rec_id}: {e}");
                    continue;
                }
            };
            rec.busy += started.elapsed();
            rec.speech_secs += seg.samples.len() as f64 / f64::from(STT_RATE);
            // Where each stretch was and what came of it, without the
            // words (the log is not the transcript). With `logging.level:
            // info,server::recorder::transcribe=debug`, a gap in a
            // transcript shows as a stretch the voice detector never
            // closed, or one the model heard nothing in. Canary gives no
            // word times: 0 words, with text, is a heard stretch.
            debug!(
                "transcriber: recording {rec_id}: {:.1} s of speech at {:.1} s: {} words, {} chars",
                seg.samples.len() as f64 / f64::from(STT_RATE),
                ms(voice.place(seg.start_sample, rate)) as f64 / 1000.0,
                heard.words.len(),
                heard.text.chars().count(),
            );
            if heard.text.is_empty() {
                continue;
            }
            let sample_of = |word_ms: u32| seg.start_sample + u64::from(word_ms) * 16;
            let words: Vec<(String, u64, u64)> = heard
                .words
                .iter()
                .map(|w| {
                    (
                        w.text.clone(),
                        ms(voice.place(sample_of(w.start_ms), rate)),
                        ms(voice.place(sample_of(w.end_ms), rate)),
                    )
                })
                .collect();
            let seg_end = seg.start_sample + seg.samples.len() as u64;
            let (start_ms, end_ms) = match (words.first(), words.last()) {
                (Some(first), Some(last)) => (first.1, last.2.max(first.1)),
                _ => (
                    ms(voice.place(seg.start_sample, rate)),
                    ms(voice.place(seg_end, rate)),
                ),
            };
            rec.pieces.push(Piece {
                speaker,
                start_ms,
                end_ms,
                text: heard.text,
                words,
            });
        }
    }

    fn close(&mut self, rec_id: u64, closing: Option<Closing>) {
        let Some(closing) = closing else {
            self.recs.remove(&rec_id);
            return;
        };
        let speakers: Vec<ClientId> = self
            .recs
            .get(&rec_id)
            .map(|r| r.voices.keys().copied().collect())
            .unwrap_or_default();
        for speaker in speakers {
            let closed = self
                .recs
                .get_mut(&rec_id)
                .and_then(|r| r.voices.get_mut(&speaker))
                .map(Voice::finish)
                .unwrap_or_default();
            self.transcribe(rec_id, speaker, closed);
        }
        let Some(rec) = self.recs.remove(&rec_id) else {
            return;
        };
        if rec.failed {
            return;
        }
        let transcript = Transcript::build(&closing.about, &closing.speakers, rec.pieces);
        info!(
            "transcriber: recording {rec_id}: {} turns from {} segments ({} failed), \
             {:.0} s of speech in {:.1?}",
            transcript.turns.len(),
            rec.segments,
            rec.errors,
            rec.speech_secs,
            rec.busy,
        );
        if transcript.turns.is_empty() {
            info!("transcriber: recording {rec_id}: nobody was heard; no transcript");
            return;
        }
        match store_files(&closing, &transcript) {
            Ok(files) => {
                let _ = self.events.send(RecEvent::Transcript { rec_id, files });
            }
            Err(e) => warn!("transcriber: recording {rec_id}: could not store the transcript: {e}"),
        }
    }
}

/// The transcript's three files, written to the spool and moved into
/// the blob store under their hash.
fn store_files(closing: &Closing, transcript: &Transcript) -> std::io::Result<Vec<TranscriptFile>> {
    fs::create_dir_all(&closing.spool)?;
    let mut files = Vec::new();
    for (ext, mime, body) in [
        ("txt", "text/plain; charset=utf-8", transcript.to_text()),
        ("json", "application/json", transcript.to_json()),
        ("vtt", "text/vtt", transcript.to_vtt()),
    ] {
        let part = closing
            .spool
            .join(format!("{}-transcript.{ext}.part", closing.about.rec_id));
        fs::write(&part, body)?;
        let (blob_id, size) = super::wav::move_to_blobs(&part, &closing.blobs)?;
        files.push(TranscriptFile {
            blob_id,
            file_name: format!("{}.{ext}", closing.stem),
            mime: mime.to_string(),
            size,
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice whose clock jumped: 16 kHz sample 16 000 is timeline
    /// 48 000 (1 s at 48 kHz); a jump at sample 32 000 to 480 000 (10 s).
    fn jumped() -> Voice {
        let mut v = Voice::new(48_000, 48_000).unwrap();
        v.jumps = vec![(0, 48_000), (32_000, 480_000)];
        v
    }

    #[test]
    fn times_map_back_through_skipped_gaps() {
        let v = jumped();
        assert_eq!(v.place(0, 48_000), 48_000);
        assert_eq!(v.place(16_000, 48_000), 96_000);
        assert_eq!(v.place(31_999, 48_000), 48_000 + 31_999 * 3);
        assert_eq!(v.place(32_000, 48_000), 480_000);
        assert_eq!(v.place(48_000, 48_000), 528_000);
    }

    #[test]
    fn a_long_gap_is_padded_then_skipped_and_noted() {
        let mut v = Voice::new(48_000, 0).unwrap();
        v.feed(48_000, 0, &[0; 960]);
        assert_eq!(v.next, 960);
        // 0.5 s later: padded with silence, no jump.
        v.feed(48_000, 960 + 24_000, &[0; 960]);
        assert_eq!(v.jumps.len(), 1);
        // 10 s later: 1.2 s of padding, then a jump to where it resumed.
        let at = v.next + 480_000;
        v.feed(48_000, at, &[0; 960]);
        assert_eq!(v.jumps.len(), 2);
        assert_eq!(v.jumps[1].1, at);
        assert_eq!(v.next, at + 960);
    }

    #[test]
    fn audio_laid_over_the_last_is_fed_whole_and_its_time_noted() {
        let mut v = Voice::new(48_000, 0).unwrap();
        v.feed(48_000, 0, &[0; 960]);
        // A talk spurt placed 10 ms before the last one ended: all of
        // it goes in, and its words are timed from where it was laid.
        v.feed(48_000, 480, &[0; 960]);
        assert_eq!(v.taken, 1_920, "nothing of either frame was left out");
        assert_eq!(v.jumps.last(), Some(&(320, 480)), "the clock moved back");
        assert_eq!(v.next, 1_440);
        assert_eq!(v.place(320, 48_000), 480);
    }
}
