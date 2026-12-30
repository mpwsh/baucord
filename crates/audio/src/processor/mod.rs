//! Audio processor trait and pipeline chain.
//!
//! Defines a common interface for audio processing stages that compose
//! into ordered chains. Each processor receives a mutable frame of f32
//! samples and transforms it in-place, reading and writing shared
//! metadata through [`FrameContext`].
//!
//! ## Design principles
//!
//! - **Zero-alloc hot path**: processors work on borrowed `&mut [f32]`
//!   slices and fixed-size scratch — no allocation per frame.
//! - **Frame metadata via context**: processors communicate state
//!   (e.g., "gate is open", "`RNNoise` thinks this is speech") through
//!   [`FrameContext`], not return values, so information flows downstream
//!   naturally.
//! - **Bypass via context**: processors that can be toggled at runtime
//!   check a field in [`FrameContext`] and early-return when disabled.
//!   The chain always has the same shape — good for debugging.
//! - **Stateful + Send**: processors own their state (envelopes,
//!   coefficients, buffers) and must be `Send` for the worker thread.
//!   They don't need `Sync` — only the worker calls `process`.
//!
//! ## Frame length
//!
//! One frame is [`crate::FRAME_SIZE`] samples (20 ms at 48 kHz). Stages
//! with per-frame smoothing coefficients are tuned for that cadence.

pub mod agc;
pub mod clamp;
pub mod compressor;
pub mod denoise;
pub mod gain;
pub mod gate;
pub mod level_meter;
pub mod limiter;
pub mod rest;
pub mod speaking;

// ── Shared utilities ────────────────────────────────────────────────────

/// Compute RMS (root mean square) of a sample buffer.
///
/// Used by gate, AGC, and level metering. Centralised here to avoid
/// duplicating the same three-line function across processors.
#[expect(
    clippy::cast_precision_loss,
    reason = "frame length ≤ 960 samples, well within f32 precision"
)]
#[must_use]
pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

// ── Frame context ───────────────────────────────────────────────────────

/// Metadata that flows through the processor chain alongside the audio.
///
/// Processors read and write fields here to coordinate behaviour.
/// The worker thread populates config fields (from atomics) once per
/// frame before calling the chain, and reads result fields after.
///
/// Stack-allocated, cheap to create per frame.
#[derive(Debug, Clone)]
pub struct FrameContext {
    // ── Pipeline config (set by worker before chain runs) ───────────
    // Noise suppression, AGC and the compressor were switches here that
    // nothing ever turned off, with a bypass branch each: they always run.
    /// Input gain multiplier (read from user setting).
    pub input_gain: f32,

    /// Somebody looks at the meter of the denoised level: it has to be
    /// the true one (Settings → Audio, where the gate is set by it).
    pub metered: bool,

    // ── Inter-processor state (written/read during chain) ───────────
    /// Whether the noise gate is currently open (signal passing).
    /// Written by: `NoiseGate`. Read by: `AGC`, `Compressor`, `SpeakingIndicator`.
    pub gate_open: bool,

    /// Whether the gate is in its post-speech hold window (open, but
    /// the envelope has fallen below the close threshold). During the
    /// hold only the residual noise floor is passing, so gain stages
    /// must not adapt to it — adapting boosts the noise tail.
    /// Written by: `NoiseGate`. Read by: `AGC`, `Compressor`.
    pub gate_holding: bool,

    /// `RNNoise` VAD probability (0.0–1.0; 1.0 when denoise is bypassed).
    /// Written by: `Denoiser`. Read by: `SpeakingIndicator`.
    pub rnnoise_vad_prob: f32,

    /// Whether the frame counts as speech (with hold).
    /// Written by: `SpeakingIndicator`. Read by: the worker (stats).
    pub is_speech: bool,

    // ── Metering (written by LevelMeter instances) ──────────────────
    /// Post-denoise RMS level (0.0–1.0, scaled for UI).
    /// Used for gate threshold visualisation.
    pub denoised_level: f32,

    /// Post-pipeline RMS level (0.0–1.0, scaled for UI).
    /// What the encoder actually sees.
    pub pipeline_level: f32,
}

impl Default for FrameContext {
    fn default() -> Self {
        Self {
            input_gain: 1.0,
            metered: false,
            gate_open: true,
            gate_holding: false,
            rnnoise_vad_prob: 1.0,
            is_speech: false,
            denoised_level: 0.0,
            pipeline_level: 0.0,
        }
    }
}

// ── Processor trait ─────────────────────────────────────────────────────

/// Trait for audio processing stages.
///
/// Each processor transforms audio samples in-place and can read/write
/// the shared [`FrameContext`] to coordinate with other processors in
/// the chain.
///
/// The chain always runs every stage.
pub trait AudioProcessor: Send {
    /// Process one frame of audio in-place.
    ///
    /// The frame is always at the pipeline's internal sample rate (48 kHz)
    /// and has been resampled from the device rate before reaching here.
    ///
    /// `ctx` carries metadata from upstream processors and should be
    /// updated with any state this processor produces.
    fn process(&mut self, samples: &mut [f32], ctx: &mut FrameContext);

    /// Reset all internal state.
    ///
    /// Called on device switch, mute toggle, or other pipeline resets.
    /// After reset, the next `process` call should behave as if this
    /// is the first frame ever processed.
    fn reset(&mut self);
}

// ── The microphone's chain ──────────────────────────────────────────────

/// What every captured frame goes through, in this order: denoise →
/// (meter) → gate → AGC → compressor → gain → clamp → (meter) →
/// speaking light.
///
/// In silence the denoiser rests ([`rest::Rest`]); the others, which cost
/// next to nothing, run on.
///
/// The stages are fields. It used to be a `Vec<Box<dyn
/// AudioProcessor>>` filled by `add` calls, a shape that could change
/// at run time and never did; what does change — a stage switched off
/// — is a field of [`FrameContext`] the stage reads.
pub struct InputChain {
    rest: rest::Rest,
    denoise: denoise::Denoiser,
    denoised_level: level_meter::LevelMeter,
    gate: gate::NoiseGate,
    agc: agc::AutoGainControl,
    compressor: compressor::Compressor,
    gain: gain::GainStage,
    clamp: clamp::ClampStage,
    level: level_meter::LevelMeter,
    speaking: speaking::SpeakingIndicator,
}

impl InputChain {
    /// The chain around the three stages that carry settings and the
    /// one that drives the speaking light.
    #[must_use]
    pub fn new(
        gate: gate::NoiseGate,
        agc: agc::AutoGainControl,
        compressor: compressor::Compressor,
        speaking: speaking::SpeakingIndicator,
    ) -> Self {
        Self {
            rest: rest::Rest::default(),
            denoise: denoise::Denoiser::new(),
            denoised_level: level_meter::LevelMeter::new(level_meter::MeterTarget::Denoised),
            gate,
            agc,
            compressor,
            gain: gain::GainStage::new(),
            clamp: clamp::ClampStage::new(),
            level: level_meter::LevelMeter::new(level_meter::MeterTarget::Pipeline),
            speaking,
        }
    }

    /// The stages after the denoiser, in the order a frame meets them:
    /// the one list both `process` and `reset` walk.
    fn stages(&mut self) -> [&mut dyn AudioProcessor; 8] {
        [
            &mut self.denoised_level,
            &mut self.gate,
            &mut self.agc,
            &mut self.compressor,
            &mut self.gain,
            &mut self.clamp,
            &mut self.level,
            &mut self.speaking,
        ]
    }

    /// Process a frame through every stage in order.
    pub fn process(&mut self, samples: &mut [f32], ctx: &mut FrameContext) {
        let quiet = self.gate.is_closed() && !ctx.metered;
        if self.rest.rests(samples, quiet, self.gate.threshold()) {
            // What the closed gate makes of it anyway.
            samples.fill(0.0);
            ctx.rnnoise_vad_prob = 0.0;
        } else {
            // Woken: first what it slept through, so that it knows the
            // room the word starts in.
            for mut missed in self.rest.missed() {
                self.denoise.process(&mut missed, ctx);
            }
            self.denoise.process(samples, ctx);
        }
        for stage in self.stages() {
            stage.process(samples, ctx);
        }
    }

    /// Reset every stage: the next frame is processed as the first.
    pub fn reset(&mut self) {
        self.rest.reset();
        self.denoise.reset();
        for stage in self.stages() {
            stage.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PcmFrame, FRAME_SIZE};

    fn chain() -> InputChain {
        InputChain::new(
            gate::NoiseGate::new(std::sync::Arc::new(gate::Knobs::with_threshold(0.01)), 200),
            agc::AutoGainControl::new(30.0),
            compressor::Compressor::with_defaults(),
            speaking::SpeakingIndicator::with_flag(speaking::SpeakingFlag::new().0),
        )
    }

    /// Two seconds of a quiet room, then half a second of a vowel: a
    /// 130 Hz voice that wavers, its overtones shaped by a mouth.
    #[expect(clippy::cast_precision_loss, reason = "a sample's number")]
    fn a_word_after_silence() -> Vec<PcmFrame> {
        let mut seed = 1u32;
        let mut phase = 0.0f32;
        (0..125 * FRAME_SIZE)
            .map(|n| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let room = ((seed >> 16) as f32 / 65_536.0 - 0.5) * 0.002;
                let t = n as f32 / 48_000.0 - 2.0;
                if t < 0.0 {
                    return room;
                }
                phase += (130.0 + 6.0 * (t * 31.0).sin()) / 48_000.0;
                let voice: f32 = (1..20)
                    .map(|k| {
                        let k = k as f32;
                        let hz = 130.0 * k;
                        let mouth = 1.0 / (1.0 + ((hz - 600.0) / 250.0).powi(2))
                            + 0.4 / (1.0 + ((hz - 1_300.0) / 300.0).powi(2));
                        mouth * (std::f32::consts::TAU * phase * k).sin()
                    })
                    .sum();
                room + voice * 0.1 * (t * 40.0).min(1.0)
            })
            .collect::<Vec<f32>>()
            .as_chunks::<FRAME_SIZE>()
            .0
            .to_vec()
    }

    /// Each frame's level at the end, and the frame the gate opened at.
    fn heard(metered: bool) -> (Vec<f32>, Option<usize>) {
        let mut chain = chain();
        let mut opened = None;
        let levels = a_word_after_silence()
            .into_iter()
            .enumerate()
            .map(|(i, mut frame)| {
                let mut ctx = FrameContext {
                    metered,
                    ..FrameContext::default()
                };
                chain.process(&mut frame, &mut ctx);
                if ctx.gate_open {
                    opened.get_or_insert(i);
                }
                ctx.pipeline_level
            })
            .collect();
        (levels, opened)
    }

    /// Metered, the denoiser never rests: what it always did.
    #[test]
    fn a_word_starts_the_same_whether_the_denoiser_rested_or_not() {
        let (always, opened) = heard(true);
        let (rested, opened_rested) = heard(false);
        assert!(opened.is_some_and(|at| at >= 100), "opened at {opened:?}");
        assert_eq!(opened, opened_rested);
        for (i, (a, b)) in always.iter().zip(&rested).enumerate() {
            assert!((a - b).abs() < 0.02, "frame {i}: {a} and {b}");
        }
    }

    #[test]
    fn a_meter_that_is_looked_at_shows_the_room_and_a_silent_one_costs_nothing() {
        let level = |metered| {
            let mut chain = chain();
            let mut ctx = FrameContext::default();
            for mut frame in a_word_after_silence().into_iter().take(100) {
                ctx = FrameContext {
                    metered,
                    ..FrameContext::default()
                };
                chain.process(&mut frame, &mut ctx);
            }
            ctx.denoised_level
        };
        assert!(level(true) > 0.0);
        assert!(level(false) <= 0.0);
    }
}
