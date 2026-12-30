//! Audio pipeline diagnostics.
//!
//! Lock-free atomic counters readable from any thread.
//! Tracks everything a TeamSpeak-style client needs for its debug overlay:
//! packet rates, codec stats, bandwidth, latency budgets, and buffer health.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::aec::AecReport;

/// Shared, lock-free audio statistics.
pub struct AudioStats {
    // ── Packet stats ────────────────────────────────────────────────────
    pub packets_sent: AtomicU64,
    /// Packets handed to the engine by the application (counted at intake).
    pub packets_received: AtomicU64,
    /// Playout slots that never got their packet: concealed (FEC/PLC) or
    /// skipped by a playhead jump after a long outage.
    pub packets_lost: AtomicU64,
    /// Packets that arrived after their slot was already played/concealed.
    pub packets_late: AtomicU64,
    /// Frames dropped on the way out: capture → encoder, or encoder →
    /// network, because the consumer wasn't draining.
    pub outgoing_dropped: AtomicU64,

    // ── Codec stats ─────────────────────────────────────────────────────
    pub encode_errors: AtomicU64,
    /// Slots recovered from in-band FEC that was actually present in the
    /// following packet. (Earlier releases counted every *attempt*.)
    pub fec_recoveries: AtomicU64,
    /// Slots filled by Opus PLC, including dry-buffer extrapolation.
    pub plc_frames: AtomicU64,

    // ── Uplink loss feedback (written by the app, read by the encoder) ──
    /// Loss on *our outbound* path as a percentage (0–100), from the
    /// relay's voice receiver report (what it actually received of our
    /// packets, every 2 s — never a transport ack estimate). The decoder-side
    /// counters above only see the downlink; a user whose uplink drops
    /// packets while the downlink is clean needs this to get any FEC at
    /// all. See [`crate::VoiceChat::set_uplink_loss_pct`].
    pub uplink_loss_pct: AtomicU32,
    /// When [`Self::uplink_loss_pct`] was last written, in milliseconds
    /// since [`Self::start_time`] (0 = never). Consumers must treat a
    /// value older than their staleness bound as unknown rather than
    /// current — the transport stops refreshing it when it has nothing
    /// trustworthy to say, and a latched reading once pinned the rate
    /// controller for minutes (2026-08-30 00:17 incident).
    pub uplink_loss_updated_ms: AtomicU64,
    /// The packet-loss hint most recently applied to the Opus encoder
    /// (0–100). Diagnostic: lets the overlay show whether FEC is armed.
    pub fec_loss_hint_pct: AtomicU32,

    // ── Buffer health ───────────────────────────────────────────────────
    /// Capture glitches: engine-reported discontinuities (audio the OS
    /// dropped before we saw it) plus ring overflows on our side.
    pub input_overruns: AtomicU64,
    pub output_underruns: AtomicU64,
    /// Errors a cpal stream reported that were not its device going
    /// away (an xrun, a backend hiccup): counted apart from overruns
    /// and underruns, which the data path counts.
    pub input_errors: AtomicU64,
    pub output_errors: AtomicU64,

    // ── Device health (see `VoiceChat::service`) ────────────────────────
    /// The capture stream hit an unrecoverable error (device removed,
    /// invalidated, repeated engine failures). Cleared by a restart.
    pub input_stream_failed: AtomicBool,
    /// Same for playback.
    pub output_stream_failed: AtomicBool,
    /// The OS default capture device changed since we opened ours.
    pub default_input_changed: AtomicBool,
    /// The OS default playback device changed since we opened ours.
    pub default_output_changed: AtomicBool,
    /// A device came or came back (Windows): a side waiting for one is
    /// tried again soon. Taken by `VoiceChat::service`.
    pub device_arrived: AtomicBool,
    /// Rung by [`Self::flag`] with each of the four above: the engine's
    /// owner waits on it instead of looking at them every second. One token; rings it has not seen are one.
    trouble: (
        crossbeam_channel::Sender<()>,
        crossbeam_channel::Receiver<()>,
    ),
    /// Automatic stream restarts performed so far (both sides).
    pub stream_restarts: AtomicU64,

    // ── Link feedback in / adaptation state out ─────────────────────
    /// Round-trip time the transport reports (0 = unknown). See
    /// [`crate::VoiceChat::set_link_rtt_ms`].
    pub link_rtt_ms: AtomicU32,
    /// Opus target bitrate currently in force (bits/s).
    pub send_bitrate_bps: AtomicU32,
    /// Opus frame length per packet currently in force (20 or 40).
    pub frame_ms: AtomicU32,
    /// Rung of the adaptation ladder (0 = best quality).
    pub adapt_level: AtomicU32,
    /// Redundant audio (RED) is being sent.
    pub red_active: AtomicBool,
    /// Packets recovered at the receiver from a RED copy in a later
    /// packet (the original never arrived or arrived late).
    pub red_recoveries: AtomicU64,
    /// In a voice room (`VoiceChat::set_presence`; true until told
    /// otherwise). Out of one there is no voice link to adapt to, and
    /// the encoder thread stops looking four times a second.
    pub in_room: AtomicBool,
    /// Clock-drift windows measured, and those that left the correction
    /// on (`JitterStats`; review P3-22).
    pub drift_windows: AtomicU64,
    pub drift_on: AtomicU64,

    // ── Jitter buffer ───────────────────────────────────────────────────
    pub jitter_buffer_occupancy_ms: AtomicUsize,
    /// Current adaptive target depth in milliseconds.
    pub jitter_buffer_target_ms: AtomicUsize,

    // ── Bandwidth tracking ──────────────────────────────────────────────
    /// Total bytes of Opus data sent (excluding headers).
    pub bytes_sent: AtomicU64,
    /// Total bytes of Opus data received (excluding headers).
    pub bytes_received: AtomicU64,
    /// Most recent encoded packet size in bytes.
    pub last_packet_size: AtomicUsize,
    /// Smoothed average packet size (EMA, stored as f32 bits).
    pub avg_packet_size: AtomicU32,

    // ── Codec timing (microseconds) ─────────────────────────────────────
    /// Last encode duration in microseconds.
    pub last_encode_us: AtomicU64,
    /// Wall time of the output worker's last refill pass — decoding every
    /// peer's due slot, mixing and limiting — in microseconds. This is the
    /// number to watch when many people talk at once.
    pub last_decode_us: AtomicU64,

    // ── Levels ──────────────────────────────────────────────────────────
    /// Output (playback) RMS level, stored as f32 bits (0.0–1.0).
    pub output_level: AtomicU32,
    /// Post-denoise input level, stored as f32 bits (0.0–1.0).
    /// This is the signal level after noise suppression but before the
    /// gate — use this for the gate threshold visualization, not the raw
    /// capture level.
    pub denoised_level: AtomicU32,
    /// Frames more for which that level has to be measured: somebody
    /// reads it ([`Self::read_denoised_level`]).
    metered: AtomicU32,
    /// Post-pipeline input level, stored as f32 bits (0.0–1.0).
    /// This is what the encoder actually sees — after denoise, gate, AGC,
    /// compressor, gain, and clamp.
    pub pipeline_level: AtomicU32,

    // ── Pipeline state ──────────────────────────────────────────────────
    /// Speaking indicator: `RNNoise` speech probability + open gate, with
    /// hold (see `processor::speaking`).
    pub vad_active: AtomicBool,
    /// Whether the noise gate is currently open (passing audio).
    pub gate_active: AtomicBool,

    // ── Echo cancellation (AEC-SPEC.md §3.3) ────────────────────────────
    /// What the last stream open got: set by `VoiceChat` after capture
    /// opens, `None` while no capture stream is open. A mutex, not an
    /// atomic: written once per (re)open, read every 10 s and by the
    /// settings page — never on an audio thread.
    pub aec: Mutex<Option<AecReport>>,
    /// Bumped on every change of [`Self::aec`], so a poller compares a
    /// number instead of cloning the report every tick.
    pub aec_generation: AtomicU64,

    // ── Timing ──────────────────────────────────────────────────────────
    pub start_time: Instant,
}
impl Default for AudioStats {
    fn default() -> Self {
        Self::new()
    }
}
/// The device-health flags of [`AudioStats`], for [`AudioStats::flag`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    InputFailed,
    OutputFailed,
    DefaultInputChanged,
    DefaultOutputChanged,
    DeviceArrived,
}

impl AudioStats {
    /// The microphone's level after denoising. For the half second after
    /// each read it is measured in silence too, where the denoiser would
    /// rest (`processor::rest`): the meter by which the gate is set has
    /// to show the room.
    #[must_use]
    pub fn read_denoised_level(&self) -> f32 {
        self.metered.store(25, Ordering::Relaxed);
        f32::from_bits(self.denoised_level.load(Ordering::Relaxed))
    }

    /// The capture worker, once a frame: whether somebody reads the
    /// level. A read that falls between the two steps is lost, and the
    /// next one follows shortly.
    pub(crate) fn metered(&self) -> bool {
        let left = self.metered.load(Ordering::Relaxed);
        self.metered
            .store(left.saturating_sub(1), Ordering::Relaxed);
        left > 0
    }

    /// Raise a device-health flag and ring [`Self::trouble`]. From the
    /// streams' error paths and the device watcher: not from inside a
    /// real-time callback's every pass (the ring may take a lock when
    /// the owner is parked).
    pub fn flag(&self, health: Health) {
        let flag = match health {
            Health::InputFailed => &self.input_stream_failed,
            Health::OutputFailed => &self.output_stream_failed,
            Health::DefaultInputChanged => &self.default_input_changed,
            Health::DefaultOutputChanged => &self.default_output_changed,
            Health::DeviceArrived => &self.device_arrived,
        };
        flag.store(true, Ordering::Relaxed);
        let _ = self.trouble.0.try_send(());
    }

    /// Rings when a device-health flag was raised.
    #[must_use]
    pub fn trouble(&self) -> crossbeam_channel::Receiver<()> {
        self.trouble.1.clone()
    }

    #[must_use]
    pub fn new() -> Self {
        Self {
            packets_sent: AtomicU64::new(0),
            packets_received: AtomicU64::new(0),
            packets_lost: AtomicU64::new(0),
            packets_late: AtomicU64::new(0),
            outgoing_dropped: AtomicU64::new(0),
            encode_errors: AtomicU64::new(0),
            fec_recoveries: AtomicU64::new(0),
            plc_frames: AtomicU64::new(0),
            uplink_loss_pct: AtomicU32::new(0),
            uplink_loss_updated_ms: AtomicU64::new(0),
            fec_loss_hint_pct: AtomicU32::new(0),
            input_overruns: AtomicU64::new(0),
            output_underruns: AtomicU64::new(0),
            input_errors: AtomicU64::new(0),
            output_errors: AtomicU64::new(0),
            input_stream_failed: AtomicBool::new(false),
            output_stream_failed: AtomicBool::new(false),
            default_input_changed: AtomicBool::new(false),
            default_output_changed: AtomicBool::new(false),
            device_arrived: AtomicBool::new(false),
            trouble: crossbeam_channel::bounded(1),
            stream_restarts: AtomicU64::new(0),
            link_rtt_ms: AtomicU32::new(0),
            send_bitrate_bps: AtomicU32::new(0),
            frame_ms: AtomicU32::new(20),
            adapt_level: AtomicU32::new(0),
            red_active: AtomicBool::new(false),
            red_recoveries: AtomicU64::new(0),
            in_room: AtomicBool::new(true),
            drift_windows: AtomicU64::new(0),
            drift_on: AtomicU64::new(0),
            jitter_buffer_occupancy_ms: AtomicUsize::new(0),
            jitter_buffer_target_ms: AtomicUsize::new(0),
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            last_packet_size: AtomicUsize::new(0),
            avg_packet_size: AtomicU32::new(0.0_f32.to_bits()),
            last_encode_us: AtomicU64::new(0),
            last_decode_us: AtomicU64::new(0),
            output_level: AtomicU32::new(0.0_f32.to_bits()),
            denoised_level: AtomicU32::new(0.0_f32.to_bits()),
            metered: AtomicU32::new(0),
            pipeline_level: AtomicU32::new(0.0_f32.to_bits()),
            vad_active: AtomicBool::new(false),
            gate_active: AtomicBool::new(false),
            aec: Mutex::new(None),
            aec_generation: AtomicU64::new(0),
            start_time: Instant::now(),
        }
    }

    /// Record an encoded packet's size and update the running average.
    pub fn record_packet_sent(&self, opus_bytes: usize) {
        self.packets_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent
            .fetch_add(opus_bytes as u64, Ordering::Relaxed);
        self.last_packet_size.store(opus_bytes, Ordering::Relaxed);

        // EMA: avg = 0.9 * avg + 0.1 * new
        let prev = f32::from_bits(self.avg_packet_size.load(Ordering::Relaxed));
        let new_avg = if prev < 0.01 {
            opus_bytes as f32
        } else {
            prev * 0.9 + opus_bytes as f32 * 0.1
        };
        self.avg_packet_size
            .store(new_avg.to_bits(), Ordering::Relaxed);
    }

    /// Record a received packet's size.
    pub fn record_packet_received(&self, opus_bytes: usize) {
        self.packets_received.fetch_add(1, Ordering::Relaxed);
        self.bytes_received
            .fetch_add(opus_bytes as u64, Ordering::Relaxed);
    }

    /// Estimated send bandwidth in kbps, from what was actually sent:
    /// How long ago the relay last reported on our voice
    /// ([`Self::uplink_loss_updated_ms`]); `None` when it never has.
    /// The stamp is on this struct's own clock, so the age has to be
    /// taken here: the telemetry line subtracted it from Unix time, got
    /// decades, and always said "(idle)".
    #[must_use]
    pub fn uplink_report_age_ms(&self) -> Option<u64> {
        let updated_ms = self.uplink_loss_updated_ms.load(Ordering::Relaxed);
        if updated_ms == 0 {
            return None;
        }
        let now_ms = u64::try_from(self.start_time.elapsed().as_millis()).unwrap_or(u64::MAX);
        Some(now_ms.saturating_sub(updated_ms))
    }

    /// Opus bytes plus per-packet overhead (16-byte `PacketHeader` +
    /// 28 bytes IPv4/UDP) over the session. DTX pauses therefore lower it,
    /// as they do on the wire — the old estimate assumed 100 packets/s of
    /// average size regardless.
    pub fn estimated_send_kbps(&self) -> f32 {
        // Opus framing (~16 B) plus UDP/IP headers (28 B) per packet.
        const OVERHEAD_BYTES: f32 = 16.0 + 28.0;
        let elapsed = self.start_time.elapsed().as_secs_f32();
        if elapsed < 0.5 {
            return 0.0;
        }
        let bytes = self.bytes_sent.load(Ordering::Relaxed) as f32
            + self.packets_sent.load(Ordering::Relaxed) as f32 * OVERHEAD_BYTES;
        bytes * 8.0 / elapsed / 1000.0
    }

    /// Estimated receive bandwidth in kbps (based on actual received data rate).
    pub fn estimated_recv_kbps(&self) -> f32 {
        let elapsed = self.start_time.elapsed().as_secs_f32();
        if elapsed < 0.5 {
            return 0.0;
        }
        let bytes = self.bytes_received.load(Ordering::Relaxed) as f32;
        bytes * 8.0 / elapsed / 1000.0
    }

    /// The current echo-cancellation report, if a capture stream is open.
    #[must_use]
    pub fn aec_report(&self) -> Option<AecReport> {
        self.aec.lock().ok().and_then(|g| g.clone())
    }

    #[must_use]
    pub fn summary(&self) -> String {
        let elapsed = self.start_time.elapsed().as_secs();
        let aec = self
            .aec_report()
            .map_or_else(|| "-".to_string(), |r| r.summary());
        let sent = self.packets_sent.load(Ordering::Relaxed);
        let received = self.packets_received.load(Ordering::Relaxed);
        let lost = self.packets_lost.load(Ordering::Relaxed);

        let loss_rate = if received + lost > 0 {
            (lost as f32 / (received + lost) as f32) * 100.0
        } else {
            0.0
        };

        format!(
            "Audio ({}s) | Sent {} Recv {} Lost {} ({:.1}%) Late {} | \
             FEC {} RED {} PLC {} (hint {}%, uplink {}%) | Rate {}k/{}ms{} | Overruns {} Underruns {} Errors {}/{} Drop {} | Jitter {}ms (target {}ms) | Drift {}/{} | \
             BW ↑{:.1}kbps ↓{:.1}kbps | Pkt {}B (avg {:.0}B) | \
             Enc {}µs Dec {}µs | Encode errors {} | Device restarts {} | aec: {}",
            elapsed,
            sent,
            received,
            lost,
            loss_rate,
            self.packets_late.load(Ordering::Relaxed),
            self.fec_recoveries.load(Ordering::Relaxed),
            self.red_recoveries.load(Ordering::Relaxed),
            self.plc_frames.load(Ordering::Relaxed),
            self.fec_loss_hint_pct.load(Ordering::Relaxed),
            self.uplink_loss_pct.load(Ordering::Relaxed),
            self.send_bitrate_bps.load(Ordering::Relaxed) / 1000,
            self.frame_ms.load(Ordering::Relaxed),
            if self.red_active.load(Ordering::Relaxed) { "+RED" } else { "" },
            self.input_overruns.load(Ordering::Relaxed),
            self.output_underruns.load(Ordering::Relaxed),
            self.input_errors.load(Ordering::Relaxed),
            self.output_errors.load(Ordering::Relaxed),
            self.outgoing_dropped.load(Ordering::Relaxed),
            self.jitter_buffer_occupancy_ms.load(Ordering::Relaxed),
            self.jitter_buffer_target_ms.load(Ordering::Relaxed),
            self.drift_on.load(Ordering::Relaxed),
            self.drift_windows.load(Ordering::Relaxed),
            self.estimated_send_kbps(),
            self.estimated_recv_kbps(),
            self.last_packet_size.load(Ordering::Relaxed),
            f32::from_bits(self.avg_packet_size.load(Ordering::Relaxed)),
            self.last_encode_us.load(Ordering::Relaxed),
            self.last_decode_us.load(Ordering::Relaxed),
            self.encode_errors.load(Ordering::Relaxed),
            self.stream_restarts.load(Ordering::Relaxed),
            aec,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use super::AudioStats;

    /// The report's age is measured on the stats' own clock: unknown until the relay has reported, small right after.
    #[test]
    fn uplink_report_age_is_none_until_reported_then_small() {
        let stats = AudioStats::new();
        assert_eq!(stats.uplink_report_age_ms(), None);
        std::thread::sleep(Duration::from_millis(5));
        let now_ms = u64::try_from(stats.start_time.elapsed().as_millis()).unwrap();
        stats
            .uplink_loss_updated_ms
            .store(now_ms.max(1), Ordering::Relaxed);
        let age = stats.uplink_report_age_ms().expect("reported");
        assert!(age < 1_000, "a report just stamped reads {age} ms old");
    }
}
