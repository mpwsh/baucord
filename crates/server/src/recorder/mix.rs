//! The recorder's mixer: voice packets in, one mono timeline out.
//!
//! Sans-IO, like the transport: the caller says where on the timeline
//! each packet arrived (in output samples since the recording began)
//! and how far the timeline may be written; nothing here reads a clock.
//! That is what lets a four-hour recording be tested in milliseconds.
//!
//! Per speaker, packets wait up to [`REORDER`] for their turn by
//! sequence number. A hole is repaired from a redundant copy in a RED
//! bundle, else from Opus in-band FEC carried by the next packet, else
//! by up to [`MAX_CONCEALED`] frames of concealment, else left silent.
//! A talk spurt is placed where its first packet arrived; within it,
//! packets follow the sender's 48 kHz timestamps, moved by a frame
//! whenever the sender's clock has drifted [`DRIFT`] from arrival time
//! (a bot that never pauses): forward at once, back at most once every
//! [`PULL_EVERY`], because a frame moved back lands on the one before
//! it. A packet whose place would be
//! [`STALE`] behind its arrival starts a new spurt instead: the sender
//! paused without its clock running (a mute, a released push-to-talk
//! key). Speakers are summed, limited, and handed out [`HOLD`] behind
//! the newest arrival; a silence longer than a second goes out a second
//! at a time before the packet that ends it is placed
//! ([`Mixer::silence_before`]), so memory stays constant however long
//! the recording runs and however long nobody speaks.
//!
//! With [`Mixer::tap`] on (a transcribed recording, 1.7.0), each
//! speaker's decoded audio is also kept apart, where it was placed, for
//! [`Mixer::take_tapped`] to hand to the transcriber.

use std::collections::{BTreeMap, HashMap, VecDeque};

use protocol::{parse_voice, ClientId};

/// How long a packet waits for those before it.
pub const REORDER_MS: u64 = 400;
/// How far behind the newest arrival the timeline is written.
pub const HOLD_MS: u64 = 1_000;
/// Drift from arrival time that moves a spurt by one frame.
pub const DRIFT_MS: u64 = 60;
/// A spurt is moved back a frame at most this often, and not at all in
/// its first such stretch. Moved back, a frame is summed onto the one
/// before it: right for a clock that gains a frame in a minute, wrong
/// for a link that held half a second of speech and delivered it at
/// once, where every frame after the third came out ahead of its
/// arrival and all of them were laid on one spot. Such a burst now
/// stays end to end, late by what the link held, until the speaker's
/// next pause.
pub const PULL_EVERY_MS: u64 = 1_000;
/// A pause in a sender's timestamps this long starts a new spurt.
const SPURT_GAP_MS: u64 = 200;
/// A packet whose timestamps put it this far behind its arrival starts
/// a new spurt too. The app's media clock stands still while its
/// microphone sends nothing (muted, a push-to-talk key released, a
/// phone's microphone closed: `audio/src/encoder.rs`), so the speech
/// after such a pause carries on from the last timestamp, the pause
/// later. Above any drift ([`DRIFT_MS`] is put right a frame at a time)
/// and the delay of any link but a stalled one; below it the drift rule
/// stands. Speech a stalled link held and delivers at once reads the
/// same as the words after a mute, and is laid from its arrival too:
/// late by what the link held, whole ([`PULL_EVERY_MS`]).
pub const STALE_MS: u64 = 300;
/// Frames of concealment before a hole is left silent.
pub const MAX_CONCEALED: usize = 3;
/// A forward jump in sequence numbers past this is a restarted
/// sender, not a loss (as the relay's receiver report reads it).
const RESYNC: u64 = 1_000;

/// What the mixer did, for the log.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MixStats {
    pub packets: u64,
    pub malformed: u64,
    pub repaired_red: u64,
    pub repaired_fec: u64,
    pub concealed: u64,
    pub lost: u64,
    /// Arrived after its place on the timeline was written.
    pub too_late: u64,
}

struct Held {
    ts: u64,
    arrival: u64,
    payload: Vec<u8>,
    red: bool,
}

struct Speaker {
    decoder: opus::Decoder,
    held: BTreeMap<u64, Held>,
    /// Last sequence number seen, raw and extended to 64 bits.
    seq_raw: u32,
    seq_ext: u64,
    ts_raw: u32,
    ts_ext: u64,
    seen: bool,
    next: Option<u64>,
    /// (extended timestamp, output position) the spurt is laid from.
    anchor: Option<(u64, u64)>,
    /// Where the packet arrived that began the spurt or last moved it
    /// back a frame ([`PULL_EVERY_MS`]).
    pulled: u64,
    /// Extended 48 kHz timestamp where the last frame placed ended.
    ts_end: u64,
    /// The last frame's length, output samples.
    frame: usize,
    concealed_run: usize,
}

impl Speaker {
    /// Whether `held` begins a talk spurt, to be laid where it arrived:
    /// the speaker's first packet, one after a pause in the timestamps
    /// ([`SPURT_GAP_MS`]), or one the sender's clock would place away
    /// from its arrival.
    ///
    /// Behind it by [`STALE_MS`]: the pause before it was not counted
    /// (a mute, a released push-to-talk key). Such a packet was laid
    /// where the speech before the pause had ended, in the past: what
    /// followed a mute was dropped as too late, for as long as the
    /// mute had been, and the transcriber was handed the rest out of
    /// place.
    ///
    /// Ahead of it by [`HOLD_MS`]: a sender's clock is not trusted to
    /// place sound in the future. The drift rule moves a spurt back a
    /// frame at a time ([`Speaker::lay`]); a clock that gains faster
    /// than that outran it, and every sample up to where it pointed was
    /// held in memory.
    fn begins_spurt(&self, held: &Held, rate: u32) -> bool {
        let Some((a_ts, a_pos)) = self.anchor else {
            return true;
        };
        if held.ts > self.ts_end + 48 * SPURT_GAP_MS {
            return true;
        }
        let samples = |ms: u64| ms * u64::from(rate) / 1000;
        let by_clock = a_pos + held.ts.saturating_sub(a_ts) * u64::from(rate) / 48_000;
        by_clock + samples(STALE_MS) < held.arrival || by_clock > held.arrival + samples(HOLD_MS)
    }

    /// Where `held` goes on the timeline: by the sender's clock from
    /// the spurt's anchor, the anchor moved one frame toward the
    /// packet's arrival when the clock has drifted [`DRIFT_MS`] from
    /// it. Forward leaves a gap. Back lands on the frame before, so
    /// that way it goes at most once a [`PULL_EVERY_MS`]. A spurt has
    /// its anchor from its first packet (`place_packet`); without one
    /// the packet is laid where it arrived.
    fn lay(&mut self, held: &Held, rate: u32) -> u64 {
        let samples = |ms: u64| ms * u64::from(rate) / 1000;
        let (a_ts, mut a_pos) = self.anchor.unwrap_or((held.ts, held.arrival));
        let mut pos = a_pos + held.ts.saturating_sub(a_ts) * u64::from(rate) / 48_000;
        let frame = self.frame as u64;
        if pos + samples(DRIFT_MS) < held.arrival {
            a_pos += frame;
            pos += frame;
        } else if pos > held.arrival + samples(DRIFT_MS)
            && a_pos >= frame
            && held.arrival >= self.pulled + samples(PULL_EVERY_MS)
        {
            a_pos -= frame;
            pos -= frame;
            self.pulled = held.arrival;
        }
        self.anchor = Some((a_ts, a_pos));
        pos
    }
}

fn extend(raw: u32, last_raw: u32, last_ext: u64) -> u64 {
    let delta = i64::from(raw.wrapping_sub(last_raw) as i32);
    last_ext.saturating_add_signed(delta)
}

/// One recording's timeline.
pub struct Mixer {
    rate: u32,
    speakers: HashMap<ClientId, Speaker>,
    buf: VecDeque<i32>,
    buf_start: u64,
    newest: u64,
    scratch: Vec<i16>,
    /// Each speaker's audio as placed: `(speaker, position, samples)`.
    tapped: Option<Vec<(ClientId, u64, Vec<i16>)>>,
    pub stats: MixStats,
}

impl Mixer {
    /// A mixer writing `rate` samples a second: 48, 24 or 16 kHz, which
    /// Opus decodes to directly.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            speakers: HashMap::new(),
            buf: VecDeque::new(),
            buf_start: 0,
            newest: 0,
            // 120 ms, the longest Opus frame.
            scratch: vec![0; rate as usize * 120 / 1000],
            tapped: None,
            stats: MixStats::default(),
        }
    }

    /// Keep each speaker's audio apart too, for
    /// [`take_tapped`](Self::take_tapped).
    #[must_use]
    pub fn tap(mut self) -> Self {
        self.tapped = Some(Vec::new());
        self
    }

    /// Each speaker's audio placed since the last call, in the order it
    /// was placed: `(speaker, timeline position, samples)`.
    pub fn take_tapped(&mut self) -> Vec<(ClientId, u64, Vec<i16>)> {
        self.tapped.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Milliseconds as timeline samples.
    #[must_use]
    pub fn samples(&self, ms: u64) -> u64 {
        ms * u64::from(self.rate) / 1000
    }

    /// A voice packet from `sender` (the relay's bytes, without the
    /// sender envelope) that arrived at timeline position `arrival`.
    pub fn push(&mut self, sender: ClientId, arrival: u64, packet: &[u8]) {
        let Some((header, payload)) = parse_voice(packet) else {
            self.stats.malformed += 1;
            return;
        };
        self.stats.packets += 1;
        self.newest = self.newest.max(arrival);
        let rate = self.rate;
        let speaker = match self.speakers.entry(sender) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let Ok(decoder) = opus::Decoder::new(rate, opus::Channels::Mono) else {
                    return;
                };
                v.insert(Speaker {
                    decoder,
                    held: BTreeMap::new(),
                    seq_raw: header.seq,
                    seq_ext: u64::from(header.seq) + (1 << 32),
                    ts_raw: header.timestamp,
                    ts_ext: u64::from(header.timestamp) + (1 << 32),
                    seen: false,
                    next: None,
                    anchor: None,
                    pulled: 0,
                    ts_end: 0,
                    frame: rate as usize / 50,
                    concealed_run: 0,
                })
            }
        };
        let (seq, ts) = if speaker.seen {
            (
                extend(header.seq, speaker.seq_raw, speaker.seq_ext),
                extend(header.timestamp, speaker.ts_raw, speaker.ts_ext),
            )
        } else {
            speaker.seen = true;
            (speaker.seq_ext, speaker.ts_ext)
        };
        if seq > speaker.seq_ext {
            speaker.seq_raw = header.seq;
            speaker.seq_ext = seq;
        }
        if ts > speaker.ts_ext {
            speaker.ts_raw = header.timestamp;
            speaker.ts_ext = ts;
        }
        // A restarted sender: whatever waits is from the old stream.
        let restarted = speaker.next.is_some_and(|n| seq > n + RESYNC);
        if restarted {
            let old = std::mem::take(&mut speaker.held);
            for (key, h) in old {
                self.place_packet(sender, key, &h, None);
            }
            if let Some(sp) = self.speakers.get_mut(&sender) {
                sp.next = None;
                sp.anchor = None;
            }
        }
        let Some(speaker) = self.speakers.get_mut(&sender) else {
            return;
        };
        if speaker.next.is_some_and(|n| seq < n) {
            // A duplicate, or later than its turn: already concealed.
            self.stats.too_late += 1;
            return;
        }
        speaker.held.insert(
            seq,
            Held {
                ts,
                arrival,
                payload: payload.to_vec(),
                red: header.is_red(),
            },
        );
        self.release(sender, arrival);
    }

    /// Place every packet of `sender` whose turn has come at `now`.
    fn release(&mut self, sender: ClientId, now: u64) {
        let reorder = self.samples(REORDER_MS);
        loop {
            let Some(speaker) = self.speakers.get_mut(&sender) else {
                return;
            };
            let Some((&seq, first)) = speaker.held.iter().next() else {
                return;
            };
            let in_turn = speaker.next.is_none_or(|n| seq == n);
            if !in_turn && now.saturating_sub(first.arrival) < reorder {
                return;
            }
            let gap_from = speaker.next.filter(|n| seq > *n);
            let held = speaker.held.remove(&seq).expect("just seen");
            self.place_packet(sender, seq, &held, gap_from);
        }
    }

    /// Decode one packet onto the timeline, repairing the frames from
    /// `gap_from` up to it first.
    fn place_packet(&mut self, sender: ClientId, seq: u64, held: &Held, gap_from: Option<u64>) {
        let rate = self.rate;
        let buf_start = self.buf_start;
        let Some(sp) = self.speakers.get_mut(&sender) else {
            return;
        };
        let (primary, red) = if held.red {
            let Some(bundle) = protocol::red::decode(&held.payload) else {
                self.stats.malformed += 1;
                sp.next = Some(seq + 1);
                return;
            };
            (bundle.primary, Some(bundle))
        } else {
            (&held.payload[..], None)
        };
        // A new spurt starts where its first packet arrived.
        let new_spurt = sp.begins_spurt(held, rate);
        if new_spurt {
            sp.anchor = Some((held.ts, held.arrival.max(buf_start)));
            sp.pulled = held.arrival;
            sp.concealed_run = 0;
        }
        let pos = sp.lay(held, rate);

        let mut repaired: Vec<(u64, Vec<i16>)> = Vec::new();
        if let Some(from) = gap_from.filter(|_| !new_spurt) {
            let missing = seq - from;
            for k in (1..=missing).rev() {
                // Frame `seq - k`.
                let block = red
                    .as_ref()
                    .and_then(|b| b.redundant.iter().find(|x| u64::from(x.seq_distance) == k));
                let at = pos.saturating_sub(k * sp.frame as u64);
                if let Some(block) = block {
                    let out = &mut self.scratch;
                    if let Ok(n) = sp.decoder.decode(block.data, out, false) {
                        let block_pos = pos
                            .saturating_sub(u64::from(block.ts_offset) * u64::from(rate) / 48_000);
                        repaired.push((block_pos, out[..n].to_vec()));
                        sp.frame = n.max(1);
                        self.stats.repaired_red += 1;
                        sp.concealed_run = 0;
                        continue;
                    }
                }
                if k == 1 {
                    let n = sp.frame.min(self.scratch.len());
                    let out = &mut self.scratch[..n];
                    if let Ok(n) = sp.decoder.decode(primary, out, true) {
                        repaired.push((at, out[..n].to_vec()));
                        self.stats.repaired_fec += 1;
                        sp.concealed_run = 0;
                        continue;
                    }
                }
                if sp.concealed_run < MAX_CONCEALED {
                    let n = sp.frame.min(self.scratch.len());
                    let out = &mut self.scratch[..n];
                    if let Ok(n) = sp.decoder.decode(&[], out, false) {
                        repaired.push((at, out[..n].to_vec()));
                    }
                    sp.concealed_run += 1;
                    self.stats.concealed += 1;
                } else {
                    self.stats.lost += 1;
                }
            }
        }
        let decoded = if let Ok(n) = sp.decoder.decode(primary, &mut self.scratch, false) {
            sp.frame = n.max(1);
            sp.concealed_run = 0;
            Some(self.scratch[..n].to_vec())
        } else {
            self.stats.malformed += 1;
            None
        };
        sp.next = Some(seq + 1);
        if let Some(samples) = &decoded {
            sp.ts_end = held.ts + samples.len() as u64 * 48_000 / u64::from(rate);
        }
        for (at, samples) in repaired {
            self.add(at, &samples);
            if let Some(t) = self.tapped.as_mut() {
                t.push((sender, at, samples));
            }
        }
        if let Some(samples) = decoded {
            self.add(pos, &samples);
            if let Some(t) = self.tapped.as_mut() {
                t.push((sender, pos, samples));
            }
        }
    }

    /// Sum `samples` into the timeline from `pos`.
    fn add(&mut self, pos: u64, samples: &[i16]) {
        let end = pos + samples.len() as u64;
        if end <= self.buf_start {
            self.stats.too_late += 1;
            return;
        }
        let skip = usize::try_from(self.buf_start.saturating_sub(pos)).unwrap_or(usize::MAX);
        let from = usize::try_from(pos.saturating_sub(self.buf_start)).unwrap_or(usize::MAX);
        let needed = from + samples.len() - skip;
        if self.buf.len() < needed {
            self.buf.resize(needed, 0);
        }
        for (i, s) in samples.iter().skip(skip).enumerate() {
            self.buf[from + i] += i32::from(*s);
        }
    }

    /// Everything before `upto` is final: hand it out, limited, into
    /// `out`. The caller writes it to the file.
    pub fn drain_until(&mut self, upto: u64, out: &mut Vec<i16>) {
        // Holes held longer than the reorder window are given up on
        // first, for every speaker, so their frames land in time.
        let senders: Vec<ClientId> = self.speakers.keys().copied().collect();
        for s in senders {
            self.release(s, upto + self.samples(HOLD_MS));
        }
        while self.buf_start < upto {
            let Some(v) = self.buf.pop_front() else {
                // Nothing was placed from here on: silence, in one go.
                let silent = usize::try_from(upto - self.buf_start).unwrap_or(usize::MAX);
                out.resize(out.len().saturating_add(silent), 0);
                self.buf_start = upto;
                break;
            };
            out.push(limit(v));
            self.buf_start += 1;
        }
    }

    /// Where to write the timeline to before placing a packet that
    /// arrived at `arrival`, when nobody was heard for more than a
    /// second before it: [`HOLD_MS`] short of it. The caller hands that
    /// stretch out with [`Self::drain_step`] first. Placing the packet
    /// straight away built the whole silence in memory — four bytes a
    /// sample here, two more on the way out: half a gigabyte for half
    /// an hour of a quiet room at 48 kHz, four for four hours.
    #[must_use]
    pub fn silence_before(&self, arrival: u64) -> Option<u64> {
        (arrival > self.newest + u64::from(self.rate))
            .then(|| arrival.saturating_sub(self.samples(HOLD_MS)))
    }

    /// The next second, at most, of the timeline before `upto` into
    /// `out`. False once it is all handed out (and `out` untouched).
    pub fn drain_step(&mut self, upto: u64, out: &mut Vec<i16>) -> bool {
        if self.buf_start >= upto {
            return false;
        }
        self.drain_until(upto.min(self.buf_start + u64::from(self.rate)), out);
        true
    }

    /// What may be written now: up to [`HOLD_MS`] before the newest
    /// arrival.
    pub fn drain_ready(&mut self, out: &mut Vec<i16>) {
        let upto = self.newest.saturating_sub(self.samples(HOLD_MS));
        if upto > self.buf_start {
            self.drain_until(upto, out);
        }
    }

    /// The recording is ending: place every packet that still waits
    /// for its turn. [`Self::finish`] does this itself; a caller that
    /// hands the tail out a second at a time ([`Self::drain_step`])
    /// calls it before the first step.
    pub fn release_all(&mut self) {
        let senders: Vec<ClientId> = self.speakers.keys().copied().collect();
        for s in senders {
            self.release(s, u64::MAX / 2);
        }
    }

    /// The recording ended at `end`: place what still waits, and hand
    /// out the timeline to there.
    pub fn finish(&mut self, end: u64, out: &mut Vec<i16>) {
        self.release_all();
        self.drain_until(end, out);
        self.buf.clear();
    }

    /// Where the timeline has been written to.
    #[must_use]
    pub fn written(&self) -> u64 {
        self.buf_start
    }
}

/// A soft limiter to −1 dBFS: transparent below 0.7 of full scale,
/// a smooth knee above, never past 0.891.
fn limit(v: i32) -> i16 {
    const KNEE: f32 = 0.7;
    const CEIL: f32 = 0.891;
    let x = v as f32 / 32_768.0;
    let a = x.abs();
    let y = if a <= KNEE {
        a
    } else {
        KNEE + (CEIL - KNEE) * ((a - KNEE) / (CEIL - KNEE)).tanh()
    };
    (y.copysign(x) * 32_767.0).round() as i16
}

#[cfg(test)]
mod tests {
    use protocol::pack_voice_with_flags;

    use super::*;

    const RATE: u32 = 48_000;
    const FRAME: usize = 960;

    /// An encoder making 20 ms frames of a tone, packed as the client
    /// sends them.
    struct Talker {
        enc: opus::Encoder,
        seq: u32,
        ts: u32,
        phase: f32,
        freq: f32,
    }

    impl Talker {
        fn new(freq: f32) -> Self {
            let mut enc =
                opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
            enc.set_inband_fec(true).unwrap();
            enc.set_packet_loss_perc(20).unwrap();
            Self {
                enc,
                seq: 0,
                ts: 0,
                phase: 0.0,
                freq,
            }
        }

        fn frame_bytes(&mut self) -> Vec<u8> {
            let pcm: Vec<i16> = (0..FRAME)
                .map(|_| {
                    self.phase += self.freq / RATE as f32;
                    ((self.phase * std::f32::consts::TAU).sin() * 8_000.0) as i16
                })
                .collect();
            let mut out = vec![0u8; 400];
            let n = self.enc.encode(&pcm, &mut out).unwrap();
            out.truncate(n);
            out
        }

        /// The next packet, plain.
        fn next(&mut self) -> Vec<u8> {
            let payload = self.frame_bytes();
            let p = pack_voice_with_flags(self.seq, self.ts, 0, &payload).unwrap();
            self.seq = self.seq.wrapping_add(1);
            self.ts = self.ts.wrapping_add(FRAME as u32);
            p
        }

        /// A silent pause: timestamps run on, sequence numbers hold.
        fn pause(&mut self, ms: u32) {
            self.ts = self.ts.wrapping_add(ms * 48);
        }
    }

    fn energy(s: &[i16]) -> f64 {
        s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / s.len().max(1) as f64
    }

    #[test]
    fn two_speakers_land_where_they_arrived() {
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(440.0);
        let mut b = Talker::new(660.0);
        // A speaks from 0 to 1 s; B from 2 s to 3 s.
        for i in 0..50u64 {
            mix.push(1, i * FRAME as u64, &a.next());
        }
        for i in 0..50u64 {
            mix.push(2, 2 * 48_000 + i * FRAME as u64, &b.next());
        }
        let mut out = Vec::new();
        mix.finish(4 * 48_000, &mut out);
        assert_eq!(out.len(), 4 * 48_000);
        let sec = |k: usize| energy(&out[k * 48_000 + 4_800..(k + 1) * 48_000 - 4_800]);
        assert!(sec(0) > 1e5, "A in the first second");
        assert!(sec(1) < 1e3, "silence between");
        assert!(sec(2) > 1e5, "B in the third second");
        assert!(sec(3) < 1e3, "silence after");
    }

    #[test]
    fn the_tap_keeps_each_speaker_apart_where_they_were_placed() {
        let mut mix = Mixer::new(RATE).tap();
        let mut a = Talker::new(440.0);
        let mut b = Talker::new(660.0);
        // Both at once from 0.5 s.
        for i in 0..10u64 {
            mix.push(1, 24_000 + i * FRAME as u64, &a.next());
            mix.push(2, 24_000 + i * FRAME as u64, &b.next());
        }
        let mut out = Vec::new();
        mix.finish(48_000, &mut out);
        let tapped = mix.take_tapped();
        for who in [1, 2] {
            let theirs: Vec<&(ClientId, u64, Vec<i16>)> =
                tapped.iter().filter(|t| t.0 == who).collect();
            assert_eq!(theirs.len(), 10, "speaker {who}");
            assert_eq!(theirs[0].1, 24_000);
            // Back to back, a frame each.
            for w in theirs.windows(2) {
                assert_eq!(w[1].1, w[0].1 + FRAME as u64);
            }
            assert!(theirs.iter().all(|t| t.2.len() == FRAME));
        }
        assert!(mix.take_tapped().is_empty(), "handed out once");
        // Off by default.
        let mut plain = Mixer::new(RATE);
        plain.push(1, 0, &a.next());
        assert!(plain.take_tapped().is_empty());
    }

    /// Feed `packet` as the recorder thread does: a long silence first,
    /// a second at a time, then the packet, then what is ready.
    /// Returns the most samples `out` held at once.
    fn feed(
        mix: &mut Mixer,
        who: ClientId,
        arrival: u64,
        packet: &[u8],
        file: &mut Vec<i16>,
    ) -> usize {
        let mut out = Vec::new();
        let mut most = 0;
        if let Some(upto) = mix.silence_before(arrival) {
            while mix.drain_step(upto, &mut out) {
                most = most.max(out.len());
                file.append(&mut out);
            }
        }
        mix.push(who, arrival, packet);
        mix.drain_ready(&mut out);
        most = most.max(out.len());
        file.append(&mut out);
        most
    }

    #[test]
    fn speech_after_a_mute_lands_where_it_arrived() {
        // Half a second of speech, ten seconds muted, two of speech.
        // Muted, the app's clock stands still: the timestamps after the
        // mute carry on from the last one before it.
        let mut mix = Mixer::new(RATE).tap();
        let mut a = Talker::new(440.0);
        let mut file = Vec::new();
        for i in 0..25u64 {
            feed(&mut mix, 1, i * FRAME as u64, &a.next(), &mut file);
        }
        let unmuted = 10 * 48_000 + 24_000;
        for i in 0..100u64 {
            feed(
                &mut mix,
                1,
                unmuted + i * FRAME as u64,
                &a.next(),
                &mut file,
            );
        }
        let mut out = Vec::new();
        mix.finish(13 * 48_000, &mut out);
        file.append(&mut out);
        assert_eq!(file.len(), 13 * 48_000);
        assert_eq!(mix.stats.too_late, 0, "nothing of it was dropped");
        assert!(
            energy(&file[2_000..20_000]) > 1e5,
            "the speech before the mute"
        );
        assert!(
            energy(&file[48_000..10 * 48_000]) < 1e3,
            "the mute is silence"
        );
        let after = unmuted as usize;
        assert!(
            energy(&file[after + 4_800..after + 2 * 48_000 - 4_800]) > 1e5,
            "the two seconds after the mute are in the recording"
        );
        // The transcriber gets them where they were said, back to back.
        let tapped = mix.take_tapped();
        assert_eq!(tapped.len(), 125);
        assert_eq!(
            tapped[25].1, unmuted,
            "the first frame after the mute, at its arrival"
        );
        for w in tapped[25..].windows(2) {
            assert_eq!(w[1].1, w[0].1 + FRAME as u64);
        }
    }

    #[test]
    fn a_late_burst_and_a_drifting_clock_do_not_start_a_spurt() {
        // A link that holds 200 ms of speech and delivers it at once is
        // not a pause: the frames stay back to back.
        let mut mix = Mixer::new(RATE).tap();
        let mut a = Talker::new(440.0);
        for i in 0..25u64 {
            mix.push(1, i * FRAME as u64, &a.next());
        }
        for _ in 0..10 {
            mix.push(1, 35 * FRAME as u64, &a.next());
        }
        let mut out = Vec::new();
        mix.finish(48_000, &mut out);
        let tapped = mix.take_tapped();
        assert_eq!(tapped.len(), 35);
        // The drift rule's one frame toward the arrival, not a move to it.
        assert_eq!(
            tapped[25].1,
            26 * FRAME as u64,
            "laid by its timestamp, not where the burst arrived"
        );
    }

    #[test]
    fn a_burst_the_link_held_is_laid_end_to_end_and_never_on_one_spot() {
        // Half a second of speech, then a link that holds 400 ms of it
        // and delivers the 20 packets at once, then speech as it comes.
        // Nothing tells such a burst from the first words after a mute
        // (the timestamps carry on, the arrival is late), so it is laid
        // from where it arrived: late by what the link held, whole.
        let mut mix = Mixer::new(RATE).tap();
        let mut a = Talker::new(440.0);
        for i in 0..25u64 {
            mix.push(1, i * FRAME as u64, &a.next());
        }
        let burst = 45 * FRAME as u64;
        for _ in 0..20 {
            mix.push(1, burst, &a.next());
        }
        for i in 1..=30u64 {
            mix.push(1, burst + i * FRAME as u64, &a.next());
        }
        let mut out = Vec::new();
        mix.finish(3 * 48_000, &mut out);
        let tapped = mix.take_tapped();
        assert_eq!(tapped.len(), 75);
        assert_eq!(mix.stats.too_late, 0);
        assert_eq!(tapped[25].1, burst, "the burst begins where it arrived");
        for w in tapped[25..].windows(2) {
            assert_eq!(
                w[1].1,
                w[0].1 + FRAME as u64,
                "each frame after the one before it: none summed onto another"
            );
        }
    }

    #[test]
    fn a_clock_that_gains_is_moved_back_a_frame_at_most_once_a_second() {
        // A sender whose clock gains 2 ms a frame (ten percent fast),
        // for ten seconds without a pause, a second into the recording:
        // its frames come out ahead of their arrival, and one in fifty
        // at most is laid on the frame before it.
        let mut mix = Mixer::new(RATE).tap();
        let mut a = Talker::new(440.0);
        let mut out = Vec::new();
        for i in 0..500u64 {
            let packet = a.next();
            a.pause(2);
            mix.push(1, 48_000 + i * FRAME as u64, &packet);
            mix.drain_ready(&mut out);
        }
        mix.finish(13 * 48_000, &mut out);
        let tapped = mix.take_tapped();
        assert_eq!(tapped.len(), 500);
        let on_the_one_before = tapped
            .windows(2)
            .filter(|w| w[1].1 < w[0].1 + FRAME as u64)
            .count();
        assert!(
            (1..=10).contains(&on_the_one_before),
            "{on_the_one_before} frames laid on the one before in ten seconds"
        );
    }

    #[test]
    fn a_clock_that_runs_ahead_cannot_grow_the_timeline() {
        // A sender whose timestamps move three frames for each one it
        // sends, for a minute: its sound stays near where it arrived.
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(440.0);
        let mut out = Vec::new();
        let mut most = 0;
        for i in 0..3_000u64 {
            let packet = a.next();
            a.pause(40);
            mix.push(1, i * FRAME as u64, &packet);
            most = most.max(mix.buf.len());
            out.clear();
            mix.drain_ready(&mut out);
        }
        assert!(
            most <= 3 * 48_000,
            "{most} samples held: the timeline followed the sender's clock"
        );
    }

    #[test]
    fn a_long_silence_is_written_as_it_goes_and_never_held_in_memory() {
        // One word, four hours of a quiet room, one word.
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(440.0);
        let mut written = 0u64;
        let mut most = 0usize;
        let mut count = |mix: &mut Mixer, arrival: u64, packet: &[u8]| {
            let mut out = Vec::new();
            if let Some(upto) = mix.silence_before(arrival) {
                while mix.drain_step(upto, &mut out) {
                    most = most.max(out.len()).max(mix.buf.len());
                    written += out.len() as u64;
                    out.clear();
                }
            }
            mix.push(1, arrival, packet);
            most = most.max(mix.buf.len());
            mix.drain_ready(&mut out);
            written += out.len() as u64;
        };
        let four_hours = 4 * 3_600 * 48_000u64;
        count(&mut mix, 0, &a.next());
        a.pause(4 * 3_600 * 1_000);
        count(&mut mix, four_hours, &a.next());
        // The tail, as the recorder closes a recording.
        let end = four_hours + 4 * 3_600 * 48_000;
        mix.release_all();
        let mut out = Vec::new();
        while mix.drain_step(end, &mut out) {
            most = most.max(out.len());
            written += out.len() as u64;
            out.clear();
        }
        mix.finish(end, &mut out);
        assert_eq!(
            written + out.len() as u64,
            end,
            "every sample of the eight hours"
        );
        assert!(
            most <= 2 * 48_000,
            "at most two seconds in memory at once, not the silence: {most} samples"
        );
    }

    #[test]
    fn a_pause_is_silence_of_its_length() {
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(440.0);
        for i in 0..25u64 {
            mix.push(1, i * 960, &a.next());
        }
        a.pause(1_500);
        // The spurt after the pause arrives 2 s after the first.
        for i in 0..25u64 {
            mix.push(1, 96_000 + i * 960, &a.next());
        }
        let mut out = Vec::new();
        mix.finish(3 * 48_000, &mut out);
        assert!(energy(&out[2_000..20_000]) > 1e5);
        assert!(energy(&out[30_000..90_000]) < 1e3);
        assert!(energy(&out[98_000..116_000]) > 1e5);
    }

    #[test]
    fn reordered_packets_land_in_order_and_a_lost_one_is_repaired() {
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(300.0);
        let packets: Vec<Vec<u8>> = (0..40).map(|_| a.next()).collect();
        for (i, p) in packets.iter().enumerate() {
            if i == 10 {
                continue; // lost
            }
            // 11 arrives before 9.
            let arrival = if i == 9 {
                12
            } else if i == 11 {
                9
            } else {
                i
            } as u64
                * 960;
            mix.push(1, arrival, p);
        }
        let mut out = Vec::new();
        mix.finish(48_000, &mut out);
        assert_eq!(mix.stats.repaired_fec + mix.stats.concealed, 1);
        assert_eq!(mix.stats.too_late, 0);
        // No hole: the tone runs through frame 10.
        assert!(energy(&out[9_600..10_560]) > 1e5);
    }

    #[test]
    fn a_red_copy_repairs_exactly() {
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(500.0);
        let frames: Vec<(u32, Vec<u8>)> = (0..20)
            .map(|_| {
                let ts = a.ts;
                let f = a.frame_bytes();
                a.ts += FRAME as u32;
                (ts, f)
            })
            .collect();
        for (i, (ts, primary)) in frames.iter().enumerate() {
            if i == 7 {
                continue;
            }
            let mut payload = Vec::new();
            let red: Vec<(u32, &[u8])> = if i > 0 {
                vec![(FRAME as u32, &frames[i - 1].1[..])]
            } else {
                Vec::new()
            };
            protocol::red::encode(primary, &red, &mut payload);
            let p = pack_voice_with_flags(i as u32, *ts, protocol::voice::VOICE_FLAG_RED, &payload)
                .unwrap();
            mix.push(1, i as u64 * 960, &p);
        }
        let mut out = Vec::new();
        mix.finish(24_000, &mut out);
        assert_eq!(mix.stats.repaired_red, 1);
        assert_eq!(mix.stats.concealed, 0);
    }

    #[test]
    fn memory_stays_flat_over_a_long_recording() {
        let mut mix = Mixer::new(16_000);
        let mut a = Talker::new(200.0);
        let mut out = Vec::new();
        let mut written = 0usize;
        // Ten minutes of a sender that never pauses, drained as it goes.
        for i in 0..30_000u64 {
            mix.push(1, i * 320, &a.next());
            mix.drain_ready(&mut out);
            written += out.len();
            out.clear();
            assert!(
                mix.buf.len() < 16_000 * 2,
                "the timeline holds about a second"
            );
        }
        mix.finish(30_000 * 320, &mut out);
        written += out.len();
        assert_eq!(written, 30_000 * 320);
    }

    #[test]
    fn the_limiter_never_clips() {
        assert_eq!(limit(0), 0);
        assert_eq!(limit(1000), 1000);
        assert!(limit(200_000) <= 29_200);
        assert!(limit(-200_000) >= -29_200);
    }

    #[test]
    fn the_live_path_keeps_the_sound() {
        // As the recorder thread drives it: a drain after every push.
        let mut mix = Mixer::new(RATE);
        let mut a = Talker::new(440.0);
        let mut out = Vec::new();
        for i in 0..150u64 {
            let mut chunk = Vec::new();
            mix.push(1, i * FRAME as u64 + 5_000, &a.next());
            mix.drain_ready(&mut chunk);
            out.extend(chunk);
        }
        let mut tail = Vec::new();
        mix.finish(150 * FRAME as u64 + 10_000, &mut tail);
        out.extend(tail);
        let loud = out.iter().filter(|s| s.unsigned_abs() > 2_000).count();
        eprintln!("len {} loud {} stats {:?}", out.len(), loud, mix.stats);
        assert!(loud > 48_000, "silent: {loud}");
    }
}
