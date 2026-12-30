//! When the denoiser need not run.
//!
//! `RNNoise` takes most of what the microphone's chain costs, and ran 50
//! times a second for as long as a microphone was open, in a silent room
//! as in a loud one. Behind a shut gate its work is thrown away: the
//! frame goes out as zeros. It only ever takes sound away, so where the
//! microphone itself is well under the level the gate opens at, the gate
//! would stay shut whatever it did.
//!
//! What it must not cost is the start of a word. Three things see to it:
//! it goes on for half a second after the gate shut, so the pauses inside
//! speech never touch it; it is back at half the gate's level, before the
//! gate could open; and it first hears the last frames it slept through,
//! so its idea of the room's noise is the room's.

use super::compute_rms;
use crate::{PcmFrame, FRAME_SIZE};

/// Quiet frames (20 ms each) before it rests.
const REST_AFTER: u32 = 25;
/// Frames kept while it rests, to hear before it goes on.
const KEPT: usize = 5;
/// How loud the microphone may be, as a share of the gate's level.
const QUIET_SHARE: f32 = 0.5;

/// Whether the denoiser rests, and what it misses.
pub struct Rest {
    /// Quiet frames in a row.
    quiet: u32,
    /// The last frames it slept through, one after the other in a ring.
    kept: Vec<f32>,
    /// How many are in it, and where the next one goes.
    len: usize,
    next: usize,
}

impl Default for Rest {
    fn default() -> Self {
        Self {
            quiet: 0,
            kept: vec![0.0; KEPT * FRAME_SIZE],
            len: 0,
            next: 0,
        }
    }
}

impl Rest {
    /// Whether the denoiser may skip this frame of the microphone's.
    /// `gate_shut`: nothing passes the gate, and nobody watches the
    /// meter; `threshold` is the level that opens it.
    pub fn rests(&mut self, samples: &[f32], gate_shut: bool, threshold: f32) -> bool {
        if !gate_shut
            || samples.len() != FRAME_SIZE
            || compute_rms(samples) >= threshold * QUIET_SHARE
        {
            self.quiet = 0;
            return false;
        }
        self.quiet = self.quiet.saturating_add(1);
        if self.quiet <= REST_AFTER {
            return false;
        }
        self.kept[self.next * FRAME_SIZE..][..FRAME_SIZE].copy_from_slice(samples);
        self.next = (self.next + 1) % KEPT;
        self.len = (self.len + 1).min(KEPT);
        true
    }

    /// The frames it slept through that are kept, oldest first: once.
    pub fn missed(&mut self) -> impl Iterator<Item = PcmFrame> + '_ {
        let len = std::mem::take(&mut self.len);
        let first = self.next + KEPT - len;
        (0..len).map(move |i| {
            let mut frame = [0.0; FRAME_SIZE];
            let at = (first + i) % KEPT * FRAME_SIZE;
            frame.copy_from_slice(&self.kept[at..][..FRAME_SIZE]);
            frame
        })
    }

    /// As new: the microphone was muted, or changed.
    pub fn reset(&mut self) {
        self.quiet = 0;
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPENS_AT: f32 = 0.01;

    fn feed(rest: &mut Rest, level: f32) -> bool {
        rest.rests(&[level; FRAME_SIZE], true, OPENS_AT)
    }

    fn resting() -> Rest {
        let mut rest = Rest::default();
        for i in 0..REST_AFTER {
            assert!(!feed(&mut rest, 0.001), "rested after {i} frames");
        }
        rest
    }

    #[test]
    fn it_rests_half_a_second_into_the_quiet() {
        assert!(feed(&mut resting(), 0.001));
    }

    #[test]
    fn it_is_back_well_before_the_gate_could_open() {
        let mut rest = resting();
        assert!(feed(&mut rest, 0.004));
        assert!(!feed(&mut rest, 0.005));
        assert!(!feed(&mut rest, 0.001), "and stays for half a second");
    }

    #[test]
    fn it_never_rests_while_the_gate_is_open_or_lets_everything_through() {
        let mut rest = resting();
        assert!(!rest.rests(&[0.0; FRAME_SIZE], false, OPENS_AT));
        let mut rest = resting();
        assert!(!rest.rests(&[0.0; FRAME_SIZE], true, 0.0));
    }

    #[test]
    fn it_hears_the_last_of_what_it_missed_in_order_and_once() {
        let mut rest = resting();
        for level in [1u8, 2, 3, 4, 5, 6, 7] {
            assert!(feed(&mut rest, f32::from(level) * 1e-4));
        }
        let missed = |rest: &mut Rest| -> Vec<i32> {
            rest.missed()
                .map(|f| (f[FRAME_SIZE - 1] * 1e4).round() as i32)
                .collect()
        };
        assert_eq!(missed(&mut rest), [3, 4, 5, 6, 7]);
        assert_eq!(missed(&mut rest), []);
        assert!(feed(&mut rest, 8e-4));
        assert_eq!(missed(&mut rest), [8]);
    }
}
