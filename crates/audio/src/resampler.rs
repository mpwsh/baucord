//! High-quality resampling with rubato.
//!
//! Handles device rate ↔ 48 kHz conversion for both input and output paths.
//! Since [`crate::device`] asks every device for 48 kHz first, this is the
//! exception path (Bluetooth HFP, fixed-rate interfaces, a 44.1 kHz
//! Windows mixer), not the default one.
//!
//! ## Why sinc, not FFT
//!
//! rubato's `Fft` resamplers are cheaper per sample at a fixed ratio, but
//! they buffer a whole chunk and add roughly that much group delay — 10 ms
//! or more on each side of a call. The sinc `Async` resampler's delay is
//! `sinc_len / 2` samples (0.7 ms). For a latency-first voice path the
//! extra MACs are the right trade; the resampler is rare here anyway.
//!
//! ## Drift
//!
//! The resamplers run at a fixed ratio (`max_resample_ratio_relative =
//! 1.0`) — deliberately. Sender/receiver clock skew is corrected at the
//! receiver by the jitter buffer's per-peer rate compensation, which
//! sees the *combined* skew of both ends; steering these ratios would
//! add sinc group delay for no benefit.

use audioadapter_buffers::direct::SequentialSliceOfVecs;
use log::info;
use rubato::{
    Async, FixedAsync, Resampler as _, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

fn sinc_params() -> SincInterpolationParameters {
    SincInterpolationParameters {
        sinc_len: 64,
        // rubato 4: Option — None would auto-derive the highest
        // anti-aliasing-safe cutoff from sinc_len + window. Kept at the
        // hand-picked value to preserve the existing frequency response.
        f_cutoff: Some(0.95),
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    }
}

/// Which side of a [`Resampler`] works in chunks of a fixed length, and
/// how many frames that is; the other side follows the ratio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chunk {
    Input(usize),
    Output(usize),
}

/// One stream of interleaved `C`-channel audio from one rate to another,
/// fed whatever comes: it keeps what is short of a chunk for the next
/// push. Allocates when built and not after, so it may run on a
/// real-time worker (`out` is the caller's to size).
pub struct Resampler<const C: usize> {
    inner: Async<f32>,
    /// Each channel's frames waiting for a whole chunk.
    pending: [Vec<f32>; C],
    /// One chunk resampled.
    chunk: [Vec<f32>; C],
}

impl<const C: usize> Resampler<C> {
    /// # Errors
    /// rubato refused the ratio or the chunk.
    pub fn new(from: u32, to: u32, chunk: Chunk) -> Result<Self, Box<dyn std::error::Error>> {
        let ratio = f64::from(to) / f64::from(from);
        let (frames, fixed) = match chunk {
            Chunk::Input(frames) => (frames, FixedAsync::Input),
            Chunk::Output(frames) => (frames, FixedAsync::Output),
        };
        let inner = Async::<f32>::new_sinc(
            ratio,
            1.0, // max_resample_ratio_relative — fixed ratio, see module docs
            &sinc_params(),
            frames,
            C,
            fixed,
        )?;
        info!("Resampler: {from}Hz → {to}Hz (ratio {ratio:.4}), chunk={chunk:?}, ch={C}");
        // Room for what is left over and one generous push.
        let pending = 2 * inner.input_frames_max().max(crate::FRAME_SIZE);
        let resampled = inner.output_frames_max();
        Ok(Self {
            inner,
            pending: std::array::from_fn(|_| Vec::with_capacity(pending)),
            chunk: std::array::from_fn(|_| vec![0.0; resampled]),
        })
    }

    /// Take `interleaved` and append every whole chunk it completes to
    /// `out`, interleaved.
    ///
    /// # Errors
    /// rubato refused a chunk. What waited is dropped, so the next push
    /// starts clean.
    pub fn push(&mut self, interleaved: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        for frame in interleaved.as_chunks::<C>().0 {
            for (side, &sample) in self.pending.iter_mut().zip(frame) {
                side.push(sample);
            }
        }
        while self.input_short() == 0 {
            if let Err(e) = self.next_chunk(out) {
                self.clear();
                return Err(e);
            }
        }
        Ok(())
    }

    fn next_chunk(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let needed = self.inner.input_frames_next();
        let expected = self.inner.output_frames_next();
        let input = SequentialSliceOfVecs::new(&self.pending, C, needed)
            .map_err(|e| format!("input: {e}"))?;
        let mut output = SequentialSliceOfVecs::new_mut(&mut self.chunk, C, expected)
            .map_err(|e| format!("output: {e}"))?;
        let (_, produced) = self
            .inner
            .process_into_buffer(&input, &mut output, None)
            .map_err(|e| e.to_string())?;
        for side in &mut self.pending {
            side.drain(..needed);
        }
        for i in 0..produced {
            out.extend(self.chunk.iter().map(|side| side[i]));
        }
        Ok(())
    }

    /// Frames still missing before the next push gives anything.
    #[must_use]
    pub fn input_short(&self) -> usize {
        self.inner
            .input_frames_next()
            .saturating_sub(self.pending_frames())
    }

    /// Frames taken and not resampled yet: less than a chunk.
    #[must_use]
    pub fn pending_frames(&self) -> usize {
        self.pending[0].len()
    }

    /// The most frames one chunk gives, for sizing `out`.
    #[must_use]
    pub fn output_frames_max(&self) -> usize {
        self.inner.output_frames_max()
    }

    /// Drop what waits for a whole chunk.
    pub fn clear(&mut self) {
        for side in &mut self.pending {
            side.clear();
        }
    }
}

/// Frame count for a given duration at a sample rate.
pub fn frames_for_ms(rate: u32, ms: u32) -> usize {
    (rate as usize * ms as usize).div_ceil(1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` of a 440 Hz tone at `rate`, the channels in turn in
    /// opposite phase, interleaved.
    fn tone<const C: usize>(rate: u32, seconds: u32) -> Vec<f32> {
        (0..rate * seconds)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
                (0..C).map(move |c| if c % 2 == 0 { s } else { -s })
            })
            .collect()
    }

    /// Everything `r` makes of `src` pushed `at_a_time` samples a call.
    fn run<const C: usize>(r: &mut Resampler<C>, src: &[f32], at_a_time: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for push in src.chunks(at_a_time) {
            r.push(push, &mut out).expect("resample");
            assert!(r.input_short() > 0, "a whole chunk was left waiting");
        }
        out
    }

    /// The tone went through: about as many frames as the ratio says,
    /// at its own level, each channel in its own phase.
    fn assert_tone<const C: usize>(out: &[f32], rate: u32, seconds: u32) {
        let frames = out.len() / C;
        let want = (rate * seconds) as usize;
        assert!(
            frames <= want && frames + want / 20 > want,
            "{frames} frames of {want}"
        );
        assert_eq!(out.len() % C, 0, "whole frames only");
        // Past the filter's first ringing, the left channel is a 440 Hz
        // sine and nothing else: a sample lost or repeated between two
        // chunks would leave a residue.
        let left: Vec<f64> = out.iter().step_by(C).skip(200).map(|&s| s.into()).collect();
        let angle = |i: usize| i as f64 * 440.0 * std::f64::consts::TAU / f64::from(rate);
        let along = |f: fn(f64) -> f64| {
            let sum: f64 = left.iter().enumerate().map(|(i, s)| s * f(angle(i))).sum();
            2.0 * sum / left.len() as f64
        };
        let (sin, cos) = (along(f64::sin), along(f64::cos));
        let level = sin.hypot(cos);
        assert!((0.48..0.52).contains(&level), "level {level}, want 0.5");
        let worst = left
            .iter()
            .enumerate()
            .map(|(i, s)| (s - sin * angle(i).sin() - cos * angle(i).cos()).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.01, "off a pure tone by {worst}");
        for frame in out.as_chunks::<C>().0 {
            for (c, s) in frame.iter().enumerate() {
                let sign = if c % 2 == 0 { 1.0 } else { -1.0 };
                assert!((s * sign - frame[0]).abs() < 1e-5, "channels mixed up");
            }
        }
    }

    /// The four sites as they build it: the microphone (also at a
    /// headset's 16 kHz and a 96 kHz interface), the voice output, the
    /// shared system audio and a watched stream's own output.
    #[test]
    fn every_path_keeps_the_tone_and_the_rate() {
        for (rate, chunk) in [
            (44_100, frames_for_ms(44_100, 10)),
            (16_000, frames_for_ms(16_000, 10)),
            (96_000, crate::FRAME_SIZE),
        ] {
            let mut r = Resampler::<1>::new(rate, 48_000, Chunk::Input(chunk)).expect("build");
            let out = run(&mut r, &tone::<1>(rate, 1), 512);
            assert_tone::<1>(&out, 48_000, 1);
        }
        for rate in [44_100, 16_000] {
            let chunk = Chunk::Output(frames_for_ms(rate, 10));
            let mut r = Resampler::<1>::new(48_000, rate, chunk).expect("build");
            let out = run(&mut r, &tone::<1>(48_000, 1), 480);
            assert_tone::<1>(&out, rate, 1);
        }
        let chunk = Chunk::Input(frames_for_ms(44_100, 20));
        let mut r = Resampler::<2>::new(44_100, 48_000, chunk).expect("build");
        let out = run(&mut r, &tone::<2>(44_100, 1), 1024);
        assert_tone::<2>(&out, 48_000, 1);

        let mut r = Resampler::<2>::new(48_000, 44_100, Chunk::Input(960)).expect("build");
        let out = run(&mut r, &tone::<2>(48_000, 1), 1920);
        assert_tone::<2>(&out, 44_100, 1);
    }

    #[test]
    fn how_it_is_fed_changes_nothing() {
        let src = tone::<2>(44_100, 1);
        let build = || {
            Resampler::<2>::new(44_100, 48_000, Chunk::Input(frames_for_ms(44_100, 20)))
                .expect("build")
        };
        let once = run(&mut build(), &src, src.len());
        for at_a_time in [2, 250, 1764, 9_000] {
            let out = run(&mut build(), &src, at_a_time);
            assert!(out == once, "{at_a_time} samples a push");
        }
    }

    #[test]
    fn it_says_what_it_is_short_of() {
        let mut r = Resampler::<1>::new(44_100, 48_000, Chunk::Input(441)).expect("build");
        let mut out = Vec::new();
        assert_eq!((r.input_short(), r.pending_frames()), (441, 0));
        r.push(&[0.1; 440], &mut out).expect("resample");
        assert_eq!((r.input_short(), r.pending_frames()), (1, 440));
        assert!(out.is_empty(), "not a whole chunk yet");
        r.push(&[0.1], &mut out).expect("resample");
        assert_eq!((r.input_short(), r.pending_frames()), (441, 0));
        assert!(!out.is_empty() && out.len() <= r.output_frames_max());

        r.push(&[0.1; 100], &mut out).expect("resample");
        r.clear();
        assert_eq!((r.input_short(), r.pending_frames()), (441, 0));
    }

    /// A worker in its stride allocates nothing here.
    #[test]
    fn its_buffers_stay_where_they_are() {
        let mut r = Resampler::<1>::new(48_000, 44_100, Chunk::Output(441)).expect("build");
        let at = |r: &Resampler<1>| (r.pending[0].as_ptr(), r.chunk[0].as_ptr());
        let before = at(&r);
        let mut out = Vec::with_capacity(4 * r.output_frames_max());
        let out_at = out.as_ptr();
        for _ in 0..500 {
            out.clear();
            r.push(&[0.1; 480], &mut out).expect("resample");
        }
        assert_eq!((at(&r), out.as_ptr()), (before, out_at));
    }
}
