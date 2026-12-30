//! Frames-per-second measurement for streaming views.
//!
//! Ported unchanged from the FLTK-era `ui::fps` — toolkit-free, so it
//! moves down into app-core where the mobile shells can share it.

use std::time::{Duration, Instant};

/// Rolling per-second FPS counter.
///
/// Call [`tick`](Self::tick) once per displayed frame; the returned
/// estimate updates once per wall-clock second.
pub struct FpsCounter {
    frames_this_second: u32,
    last_fps: u32,
    last_tick: Instant,
}

impl FpsCounter {
    /// Start counting from now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            frames_this_second: 0,
            last_fps: 0,
            last_tick: Instant::now(),
        }
    }

    /// Record one frame. Returns the current FPS estimate, which
    /// updates once per second (0 until the first second completes).
    pub fn tick(&mut self) -> u32 {
        self.frames_this_second += 1;

        if self.last_tick.elapsed().as_secs_f32() >= 1.0 {
            self.last_fps = self.frames_this_second;
            self.frames_this_second = 0;
            self.last_tick = Instant::now();
        }

        self.last_fps
    }

    /// Whether the frame recorded by the latest [`tick`](Self::tick)
    /// was the first of a new second — the moment for once-per-second
    /// UI refreshes (stats labels, console summaries).
    #[must_use]
    pub fn second_started(&self) -> bool {
        self.frames_this_second == 1
    }
}

impl Default for FpsCounter {
    fn default() -> Self {
        Self::new()
    }
}

/// When several cameras' pictures are drawn: together, at most
/// [`Self::EVERY`] apart. Each comes in its own time, and drawn as it came
/// four cameras at 30 pictures a second were up to 120 draws, of the
/// whole screen each on a phone.
#[derive(Debug, Default)]
pub struct CameraPace {
    drawn: Option<Instant>,
}

impl CameraPace {
    /// A little under a 30 fps camera's interval: alone, one is drawn as
    /// it comes, however uneven it is.
    pub const EVERY: Duration = Duration::from_millis(30);

    /// How long to hold the pictures that wait; `None`: draw them now
    /// (or there are none).
    pub fn wait(&mut self, waiting: bool, now: Instant) -> Option<Duration> {
        if !waiting {
            return None;
        }
        let left = self
            .drawn
            .map(|at| (at + Self::EVERY).saturating_duration_since(now))
            .filter(|left| !left.is_zero());
        if left.is_none() {
            self.drawn = Some(now);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws in ten seconds of `cameras` at 30 fps, each a few
    /// milliseconds early or late, and the longest a picture waited.
    fn drawn(cameras: u64) -> (usize, Duration) {
        let start = Instant::now();
        let mut comes: Vec<u64> = (0..cameras)
            .flat_map(|c| (0..300).map(move |i| i * 33_333 + c * 7_100 + (i * 7 + c) % 5 * 1_000))
            .collect();
        comes.sort_unstable();
        let mut pace = CameraPace::default();
        let (mut draws, mut longest) = (0, Duration::ZERO);
        // When the timer of a held picture is up, and since when it waits.
        let mut held: Option<(Instant, Instant)> = None;
        for at in comes
            .into_iter()
            .map(|us| start + Duration::from_micros(us))
        {
            if let Some((due, since)) = held.filter(|(due, _)| *due <= at) {
                assert_eq!(pace.wait(true, due), None, "the timer is up");
                longest = longest.max(due - since);
                draws += 1;
                held = None;
            }
            match pace.wait(true, at) {
                None => draws += 1,
                Some(left) if held.is_none() => held = Some((at + left, at)),
                Some(_) => {}
            }
        }
        (draws, longest)
    }

    #[test]
    fn four_cameras_are_drawn_as_often_as_one() {
        let (one, _) = drawn(1);
        assert!((295..=300).contains(&one), "{one}");
        let (four, longest) = drawn(4);
        println!("ten seconds: {one} draws for one camera, {four} for four");
        assert!(four <= 335, "{four}, not 1200");
        assert!(longest <= CameraPace::EVERY, "{longest:?}");
    }

    #[test]
    fn nothing_waiting_is_not_a_draw() {
        let mut pace = CameraPace::default();
        let now = Instant::now();
        assert_eq!(pace.wait(false, now), None);
        assert_eq!(pace.wait(true, now), None);
        assert_eq!(pace.wait(false, now), None);
        assert!(pace.wait(true, now).is_some());
    }
}
