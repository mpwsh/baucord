//! What a phone's camera path decides about a picture, apart from the
//! phone so that it is tested everywhere: which way up it is seen, the
//! size and rate to open the camera at, and keeping to that rate. What it
//! does to the picture's bytes is `crate::nv12`.
//!
//! A phone's camera is a small sideways desktop one: its sensor is
//! mounted along the long side, and the phone is held either way. The
//! frames are turned before the encoder, so that nobody who receives
//! them has to know how the phone was held.

use std::time::{Duration, Instant};

/// The frame rate a phone sends at most: smooth enough for a face, and
/// a fifth less for the encoder than a webcam's thirty.
pub const PHONE_FPS: u32 = 24;

/// A turn clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Turn {
    /// The nearest quarter to `degrees` clockwise, any multiple of a
    /// full turn away.
    #[must_use]
    pub const fn from_degrees(degrees: i32) -> Self {
        match (degrees.rem_euclid(360) + 45) / 90 {
            1 => Self::Quarter,
            2 => Self::Half,
            3 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }

    /// How a camera's picture turns to be upright on a screen turned
    /// `display` degrees from its natural way up. `sensor` is how far
    /// the camera is mounted from it. A front camera looks back at the
    /// person, so the screen's turn adds instead of taking away.
    #[must_use]
    pub const fn for_camera(sensor: i32, display: i32, front: bool) -> Self {
        Self::from_degrees(if front {
            sensor + display
        } else {
            sensor - display
        })
    }

    /// The size of a `width × height` picture once turned.
    #[must_use]
    pub const fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::None | Self::Half => (width, height),
            Self::Quarter | Self::ThreeQuarters => (height, width),
        }
    }
}

/// The size to open a phone's camera at, of those it `offers`: the
/// smallest whose short side is at least `short`, else the largest.
/// Of two as large, the squarer one: it shows more in a square tile.
#[must_use]
pub fn pick_size(offers: &[(u32, u32)], short: u32) -> Option<(u32, u32)> {
    offers.iter().copied().min_by_key(|&(w, h)| {
        let (long, small) = (w.max(h), w.min(h));
        if small >= short {
            (false, small, long)
        } else {
            (true, u32::MAX - small, long)
        }
    })
}

/// The rates to ask of a phone's camera, of the `(least, most)` it
/// `offers`: the lowest that reaches [`PHONE_FPS`], and of those the one
/// that may fall nearest to 15, for a picture in a dark room.
#[must_use]
pub fn pick_rate(offers: &[(i32, i32)]) -> Option<(i32, i32)> {
    let wanted = PHONE_FPS as i32;
    offers.iter().copied().min_by_key(|&(least, most)| {
        let rate = if most >= wanted {
            most - wanted
        } else {
            1_000 + wanted - most
        };
        (rate, (least - 15).abs())
    })
}

/// Lets through [`PHONE_FPS`] pictures a second of a camera that gives
/// more. It counts from the pictures let through, not from a clock of
/// its own: no timer.
#[derive(Debug, Default)]
pub struct Pace {
    due: Option<Instant>,
}

impl Pace {
    /// Whether the picture that came at `now` is one to send.
    pub fn take(&mut self, now: Instant) -> bool {
        const STEP: Duration = Duration::from_micros(1_000_000 / PHONE_FPS as u64);
        // Cameras are early and late by a few milliseconds: one that
        // gives exactly the rate must not lose every other picture.
        const EARLY: Duration = Duration::from_millis(8);
        match self.due {
            Some(due) if now + EARLY < due => false,
            // Behind by more than a picture (a stall): start over
            // rather than let a burst through.
            Some(due) if now < due + STEP => {
                self.due = Some(due + STEP);
                true
            }
            _ => {
                self.due = Some(now + STEP);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_picture_has_its_sides_swapped() {
        assert_eq!(Turn::Quarter.size(640, 480), (480, 640));
        assert_eq!(Turn::ThreeQuarters.size(640, 480), (480, 640));
        assert_eq!(Turn::Half.size(640, 480), (640, 480));
    }

    /// Android's usual mounting: 90° behind, 270° in front.
    #[test]
    fn both_cameras_are_upright_however_the_phone_is_held() {
        let back = |display| Turn::for_camera(90, display, false);
        let front = |display| Turn::for_camera(270, display, true);
        assert_eq!(back(0), Turn::Quarter);
        assert_eq!(front(0), Turn::ThreeQuarters);
        // Turned on its left side, both sensors lie as the screen does.
        assert_eq!(back(90), Turn::None);
        assert_eq!(front(90), Turn::None);
        assert_eq!(back(270), Turn::Half);
        assert_eq!(front(270), Turn::Half);
        assert_eq!(back(180), Turn::ThreeQuarters);
        assert_eq!(front(180), Turn::Quarter);
    }

    #[test]
    fn the_smallest_size_that_is_tall_enough_is_opened() {
        let offers = [
            (4000, 3000),
            (1280, 720),
            (640, 480),
            (800, 480),
            (320, 240),
        ];
        assert_eq!(pick_size(&offers, 480), Some((640, 480)));
        assert_eq!(pick_size(&offers, 720), Some((1280, 720)));
        assert_eq!(pick_size(&[(320, 240), (352, 288)], 480), Some((352, 288)));
        assert_eq!(pick_size(&[], 480), None);
    }

    #[test]
    fn the_rate_is_the_lowest_that_is_smooth_and_may_fall_in_the_dark() {
        let usual = [(15, 15), (15, 24), (24, 24), (7, 30), (30, 30)];
        assert_eq!(pick_rate(&usual), Some((15, 24)));
        assert_eq!(
            pick_rate(&[(7, 30), (15, 30), (30, 30), (60, 60)]),
            Some((15, 30))
        );
        assert_eq!(pick_rate(&[(10, 15), (15, 20)]), Some((15, 20)));
        assert_eq!(pick_rate(&[]), None);
    }

    /// How many of a second's pictures go through, from a camera of
    /// `fps` whose pictures are up to 6 ms early or late.
    fn sent_in_a_second(fps: u32) -> usize {
        let start = Instant::now() + Duration::from_secs(1);
        let mut pace = Pace::default();
        (0..fps)
            .filter(|i| {
                let jitter = Duration::from_millis(u64::from(i * 7 % 13));
                pace.take(start + Duration::from_micros(1_000_000 / u64::from(fps)) * *i + jitter)
            })
            .count()
    }

    #[test]
    fn a_fast_camera_is_thinned_and_a_slow_one_is_not() {
        assert_eq!(sent_in_a_second(15), 15);
        assert_eq!(sent_in_a_second(24), 24);
        assert!((23..=26).contains(&sent_in_a_second(30)));
        assert!((23..=26).contains(&sent_in_a_second(60)));
    }

    #[test]
    fn after_a_stall_no_burst_goes_through() {
        let start = Instant::now();
        let mut pace = Pace::default();
        assert!(pace.take(start));
        let later = start + Duration::from_secs(5);
        let through = (0..10)
            .filter(|i| pace.take(later + Duration::from_millis(*i)))
            .count();
        assert_eq!(through, 1);
    }
}
