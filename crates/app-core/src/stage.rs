//! Channel view: who gets a tile.
//!
//! Every tile is the same square, so there is room for a number of them
//! ([`Picker::pick`]'s `room`) and no more. In this order: whoever
//! shares their screen, so there is always a tile to open their stream
//! from; whoever has a camera on, in the order they turned it on, which
//! speech never changes; then people without a camera while they speak.
//! Everyone else is one last tile, "+N more". With nobody on camera and
//! nobody sharing, everyone has a tile while they fit.
//!
//! The clock is the caller's, and [`Pick::again_at`] says when a pick
//! would come out different with nobody saying anything new: one timer
//! for that moment, none otherwise.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Speech shorter than this brings nobody a tile: a cough, a click.
pub const SPOKE_FOR: Duration = Duration::from_millis(500);
/// A tile speech brought stays this long after it, so that a pause for
/// breath does not take it away.
pub const STAYS_FOR: Duration = Duration::from_secs(3);

/// Someone in our channel, as the roster has them.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the roster row's flags one to one"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person {
    pub id: u64,
    pub sharing: bool,
    pub camera: bool,
    pub speaking: bool,
}

/// Who shows, in order, and who does not.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pick {
    pub tiles: Vec<u64>,
    pub more: Vec<u64>,
    /// When to pick again if nothing changes before.
    pub again_at: Option<Instant>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Voice {
    /// Speaking since.
    since: Option<Instant>,
    /// Last heard, once it had lasted [`SPOKE_FOR`].
    heard: Option<Instant>,
}

/// Remembers the order cameras came on and who spoke when.
#[derive(Debug, Default)]
pub struct Picker {
    cameras: Vec<u64>,
    voices: HashMap<u64, Voice>,
}

impl Picker {
    /// The tiles for `people`, in roster order, with room for `room` of
    /// them (the last one, "+N more", included).
    #[must_use]
    pub fn pick(&mut self, people: &[Person], room: usize, now: Instant) -> Pick {
        self.remember(people, now);
        let room = room.max(1);
        let is_camera = |id: &u64| self.cameras.contains(id);
        let sharing: Vec<u64> = people.iter().filter(|p| p.sharing).map(|p| p.id).collect();
        let cameras: Vec<u64> = self
            .cameras
            .iter()
            .copied()
            .filter(|id| !sharing.contains(id))
            .collect();
        let crowd = sharing.is_empty() && cameras.is_empty();

        let mut again_at = None;
        let mut speakers = Vec::new();
        for p in people {
            if sharing.contains(&p.id) || is_camera(&p.id) {
                continue;
            }
            let (shows, change) = self.speaker(p.id, now);
            if shows {
                speakers.push(p.id);
            }
            // With room for everyone speech changes nothing.
            if !crowd || people.len() > room {
                again_at = [again_at, change].into_iter().flatten().min();
            }
        }

        let mut tiles: Vec<u64> = sharing.iter().copied().chain(cameras).collect();
        if crowd && people.len() <= room {
            tiles = people.iter().map(|p| p.id).collect();
        } else {
            tiles.extend(speakers);
            if crowd {
                // Speakers first, then the rest, as far as they go.
                let rest = people.iter().map(|p| p.id).filter(|id| !tiles.contains(id));
                let rest: Vec<u64> = rest.collect();
                tiles.extend(rest);
            }
        }
        let everyone = tiles.len() == people.len();
        if tiles.len() > room || (!everyone && tiles.len() == room) {
            self.make_room(&mut tiles, &sharing, room - 1);
        }
        let more = people
            .iter()
            .map(|p| p.id)
            .filter(|id| !tiles.contains(id))
            .collect();
        Pick {
            tiles,
            more,
            again_at,
        }
    }

    fn remember(&mut self, people: &[Person], now: Instant) {
        self.cameras
            .retain(|id| people.iter().any(|p| p.id == *id && p.camera));
        for p in people.iter().filter(|p| p.camera) {
            if !self.cameras.contains(&p.id) {
                self.cameras.push(p.id);
            }
        }
        self.voices
            .retain(|id, _| people.iter().any(|p| p.id == *id));
        for p in people {
            let voice = self.voices.entry(p.id).or_default();
            if let Some(since) = voice.since
                && now.duration_since(since) >= SPOKE_FOR
            {
                voice.heard = Some(now);
            }
            match (p.speaking, voice.since) {
                (true, None) => voice.since = Some(now),
                (false, Some(_)) => voice.since = None,
                _ => {}
            }
        }
    }

    /// Whether speech gives `id` a tile now, and when that changes by
    /// itself.
    fn speaker(&self, id: u64, now: Instant) -> (bool, Option<Instant>) {
        let voice = self.voices.get(&id).copied().unwrap_or_default();
        let long_enough = voice.since.map(|since| since + SPOKE_FOR);
        if long_enough.is_some_and(|at| at <= now) {
            return (true, None);
        }
        let until = voice.heard.map(|heard| heard + STAYS_FOR);
        match until.filter(|until| *until > now) {
            Some(until) => (true, Some(long_enough.map_or(until, |at| at.min(until)))),
            None => (false, long_enough),
        }
    }

    /// Down to `keep` tiles: those heard least recently go first, but
    /// never a sharer while anyone else is left.
    fn make_room(&self, tiles: &mut Vec<u64>, sharing: &[u64], keep: usize) {
        while tiles.len() > keep {
            let heard = |id: &u64| self.voices.get(id).and_then(|v| v.heard);
            let out = tiles
                .iter()
                .enumerate()
                .filter(|(_, id)| !sharing.contains(id))
                // The last of the equally quiet, so the first cameras
                // on keep their places.
                .min_by_key(|(i, id)| (heard(id), std::cmp::Reverse(*i)))
                .map_or(tiles.len() - 1, |(i, _)| i);
            tiles.remove(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet(id: u64) -> Person {
        Person {
            id,
            sharing: false,
            camera: false,
            speaking: false,
        }
    }
    fn on_camera(id: u64) -> Person {
        Person {
            camera: true,
            ..quiet(id)
        }
    }
    fn speaks(p: Person) -> Person {
        Person {
            speaking: true,
            ..p
        }
    }
    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn everyone_has_a_tile_while_nobody_is_on_camera_and_they_fit() {
        let pick = Picker::default().pick(&[quiet(1), quiet(2), quiet(3)], 6, Instant::now());
        assert_eq!(pick.tiles, [1, 2, 3]);
        assert!(pick.more.is_empty() && pick.again_at.is_none());
    }

    #[test]
    fn a_crowd_with_no_camera_leaves_the_last_tile_for_the_rest() {
        let people: Vec<Person> = (1..=8).map(quiet).collect();
        let pick = Picker::default().pick(&people, 6, Instant::now());
        assert_eq!(pick.tiles, [1, 2, 3, 4, 5]);
        assert_eq!(pick.more, [6, 7, 8]);
    }

    #[test]
    fn cameras_keep_the_order_they_came_on_whoever_speaks() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let _ = picker.pick(&[quiet(1), on_camera(2), quiet(3)], 9, t);
        let _ = picker.pick(&[on_camera(1), on_camera(2), quiet(3)], 9, t + MS(10));
        let people = [speaks(on_camera(1)), on_camera(2), quiet(3)];
        let _ = picker.pick(&people, 9, t + MS(20));
        let pick = picker.pick(&people, 9, t + MS(5000));
        assert_eq!(pick.tiles, [2, 1]);
        assert_eq!(pick.more, [3]);
    }

    #[test]
    fn whoever_shares_comes_first_and_only_once() {
        let sharer = Person {
            sharing: true,
            camera: true,
            ..quiet(3)
        };
        let pick = Picker::default().pick(&[on_camera(1), quiet(2), sharer], 9, Instant::now());
        assert_eq!(pick.tiles, [3, 1]);
        assert_eq!(pick.more, [2]);
    }

    #[test]
    fn a_speaker_without_a_camera_appears_after_half_a_second() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let people = [on_camera(1), speaks(quiet(2))];
        let first = picker.pick(&people, 9, t);
        assert_eq!(first.tiles, [1]);
        assert_eq!(first.again_at, Some(t + SPOKE_FOR));
        let then = picker.pick(&people, 9, t + SPOKE_FOR);
        assert_eq!(then.tiles, [1, 2]);
        assert_eq!(then.again_at, None, "speaking on changes nothing");
    }

    #[test]
    fn a_speakers_tile_stays_three_seconds_and_then_goes() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let _ = picker.pick(&[on_camera(1), speaks(quiet(2))], 9, t);
        let stopped = t + MS(2000);
        let quiet_now = [on_camera(1), quiet(2)];
        let after = picker.pick(&quiet_now, 9, stopped);
        assert_eq!(after.tiles, [1, 2]);
        assert_eq!(after.again_at, Some(stopped + STAYS_FOR));
        assert_eq!(picker.pick(&quiet_now, 9, stopped + MS(2999)).tiles, [1, 2]);
        let gone = picker.pick(&quiet_now, 9, stopped + STAYS_FOR);
        assert_eq!(gone.tiles, [1]);
        assert_eq!(gone.again_at, None);
    }

    #[test]
    fn a_cough_brings_nobody_a_tile() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let _ = picker.pick(&[on_camera(1), speaks(quiet(2))], 9, t);
        let pick = picker.pick(&[on_camera(1), quiet(2)], 9, t + MS(300));
        assert_eq!(pick.tiles, [1]);
        assert_eq!(pick.again_at, None);
    }

    #[test]
    fn with_no_room_the_camera_heard_longest_ago_joins_the_rest() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people: Vec<Person> = (1..=5).map(on_camera).collect();
        for (i, at) in [(0, 0), (1, 2000), (3, 4000)] {
            people[i].speaking = true;
            let _ = picker.pick(&people, 9, t + MS(at));
            people[i].speaking = false;
            let _ = picker.pick(&people, 9, t + MS(at + 1000));
        }
        // Room for three cameras and the last tile: 1, 2 and 4 spoke.
        let pick = picker.pick(&people, 4, t + MS(9000));
        assert_eq!(pick.tiles, [1, 2, 4]);
        assert_eq!(pick.more, [3, 5]);
    }

    #[test]
    fn a_sharer_keeps_a_tile_when_there_is_hardly_room() {
        let sharer = Person {
            sharing: true,
            ..quiet(9)
        };
        let mut people: Vec<Person> = (1..=5).map(on_camera).collect();
        people.push(sharer);
        let pick = Picker::default().pick(&people, 2, Instant::now());
        assert_eq!(pick.tiles, [9]);
        assert_eq!(pick.more.len(), 5);
    }

    #[test]
    fn as_many_as_fit_exactly_need_no_last_tile() {
        let people: Vec<Person> = (1..=4).map(on_camera).collect();
        let pick = Picker::default().pick(&people, 4, Instant::now());
        assert_eq!(pick.tiles.len(), 4);
        assert!(pick.more.is_empty());
    }
}
