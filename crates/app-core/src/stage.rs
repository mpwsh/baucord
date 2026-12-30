//! Channel view: who gets a tile, and where.
//!
//! Every tile is the same square, so there is room for a number of them
//! ([`Picker::pick`]'s `room`) and no more. While everyone fits, everyone
//! has one. After that the tiles are the people heard last, and the rest
//! are a number, "+2 more".
//!
//! A tile never moves. When someone without one speaks, they take the
//! place of whoever has been quiet the longest, and nobody else's changes.
//! Turning a camera on counts as speaking. Whoever shares their screen
//! has a tile at once and keeps it, so there is always one to open their
//! stream from.
//!
//! The clock is the caller's, and [`Pick::again_at`] says when a pick
//! would come out different with nobody saying anything new: one timer
//! for that moment, none otherwise.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Speech shorter than this brings nobody a tile: a cough, a click.
pub const SPOKE_FOR: Duration = Duration::from_millis(500);
/// Nobody loses their tile sooner than this after they spoke, so that a
/// pause for breath does not take it away.
pub const STAYS_FOR: Duration = Duration::from_secs(3);

/// How many lines a camera's picture needs on its short side, by how many
/// tiles share the window: a square of one or two is as large as the
/// window, one of a dozen is a stamp. What a room costs to decode stays
/// about what a full one does.
#[must_use]
pub const fn camera_lines(tiles: usize) -> u32 {
    match tiles {
        0..=2 => 1080,
        3..=6 => 480,
        _ => 360,
    }
}

/// Someone in our channel, as the roster has them.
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
    /// Last heard, once it had lasted [`SPOKE_FOR`], or when their
    /// camera came on.
    heard: Option<Instant>,
    camera: bool,
}

/// When someone was last heard: later is greater, and someone still
/// speaking later than someone who stopped this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Heard {
    at: Instant,
    still: bool,
}

impl Voice {
    fn hears(&mut self, speaking: bool, now: Instant) {
        self.heard = self.last(now).map(|last| last.at);
        self.since = speaking.then(|| self.since.unwrap_or(now));
    }

    fn last(&self, now: Instant) -> Option<Heard> {
        let long_enough = |since: &Instant| now.duration_since(*since) >= SPOKE_FOR;
        let speaks = self.since.filter(long_enough).map(|_| Heard {
            at: now,
            still: true,
        });
        speaks.or(self.heard.map(|at| Heard { at, still: false }))
    }
}

/// Who should have a tile before whom: the greater. Sharers, then the
/// ones heard last; of people never heard, those on camera, then the
/// roster's order.
type Rank = (bool, Option<Heard>, bool, Reverse<usize>);

/// Remembers who has which tile and who spoke when.
#[derive(Debug, Default)]
pub struct Picker {
    shown: Vec<u64>,
    voices: HashMap<u64, Voice>,
}

impl Picker {
    /// Someone began to speak or stopped. For every such edge, picked or
    /// not: a room that fits today may not once two more have come.
    pub fn hears(&mut self, id: u64, speaking: bool, now: Instant) {
        if let Some(voice) = self.voices.get_mut(&id) {
            voice.hears(speaking, now);
        }
    }

    /// The tiles for `people`, in roster order, with room for `room` of
    /// them.
    #[must_use]
    pub fn pick(&mut self, people: &[Person], room: usize, now: Instant) -> Pick {
        self.remember(people, now);
        let rank = |id: u64| -> Rank {
            let voice = self.voices.get(&id).copied().unwrap_or_default();
            let at = people.iter().position(|p| p.id == id);
            let person = at.map(|at| people[at]);
            (
                person.is_some_and(|p| p.sharing),
                voice.last(now),
                voice.camera,
                Reverse(at.unwrap_or(usize::MAX)),
            )
        };
        let mut shown = std::mem::take(&mut self.shown);
        shown.retain(|id| people.iter().any(|p| p.id == *id));
        let mut hidden: Vec<u64> = people
            .iter()
            .map(|p| p.id)
            .filter(|id| !shown.contains(id))
            .collect();

        let room = room.max(1);
        while shown.len() > room {
            let Some(last) = place_of(&shown, |a, b| rank(a) < rank(b)) else {
                break;
            };
            hidden.push(shown.remove(last));
        }
        while shown.len() < room {
            let Some(first) = place_of(&hidden, |a, b| rank(a) > rank(b)) else {
                break;
            };
            shown.push(hidden.remove(first));
        }

        let mut again_at = None;
        while let (Some(first), Some(last)) = (
            place_of(&hidden, |a, b| rank(a) > rank(b)),
            place_of(&shown, |a, b| rank(a) < rank(b)),
        ) {
            let (comes, goes) = (rank(hidden[first]), rank(shown[last]));
            // Only a sharer comes for sharing, and only for being heard
            // since does anyone else.
            let shares = comes.0 && !goes.0;
            if goes.0 || !(shares || comes.1 > goes.1) {
                break;
            }
            let stays = goes.1.map(|heard| heard.at + STAYS_FOR);
            if let Some(until) = stays.filter(|until| !shares && *until > now) {
                again_at = Some(until);
                break;
            }
            std::mem::swap(&mut hidden[first], &mut shown[last]);
        }
        // Speaking, but not for long enough yet.
        let soon = hidden
            .iter()
            .filter_map(|id| self.voices.get(id)?.since)
            .map(|since| since + SPOKE_FOR)
            .filter(|at| *at > now);
        let again_at = soon.chain(again_at).min();

        self.shown = shown;
        Pick {
            tiles: self.shown.clone(),
            more: people
                .iter()
                .map(|p| p.id)
                .filter(|id| hidden.contains(id))
                .collect(),
            again_at,
        }
    }

    fn remember(&mut self, people: &[Person], now: Instant) {
        self.voices
            .retain(|id, _| people.iter().any(|p| p.id == *id));
        for p in people {
            let voice = self.voices.entry(p.id).or_default();
            voice.hears(p.speaking, now);
            if p.camera && !voice.camera {
                voice.heard = Some(now);
            }
            voice.camera = p.camera;
        }
    }
}

/// Where the one is that comes `before` every other.
fn place_of(ids: &[u64], before: impl Fn(u64, u64) -> bool) -> Option<usize> {
    (0..ids.len()).reduce(|best, i| if before(ids[i], ids[best]) { i } else { best })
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
    fn crowd(n: u64) -> Vec<Person> {
        (1..=n).map(quiet).collect()
    }
    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// `id` speaks from `at` for a second; the pick a moment into it.
    fn speaks(picker: &mut Picker, people: &[Person], room: usize, id: u64, at: Instant) -> Pick {
        let mut people = people.to_vec();
        let who = people.iter().position(|p| p.id == id).expect("is there");
        people[who].speaking = true;
        let _ = picker.pick(&people, room, at);
        let pick = picker.pick(&people, room, at + SPOKE_FOR);
        picker.hears(id, false, at + MS(1000));
        pick
    }

    #[test]
    fn everyone_has_a_tile_while_they_fit_cameras_or_not() {
        let mut people = crowd(6);
        people[1].camera = true;
        people[4].sharing = true;
        let pick = Picker::default().pick(&people, 6, Instant::now());
        assert_eq!(pick.tiles.len(), 6);
        assert!(pick.more.is_empty() && pick.again_at.is_none());
    }

    #[test]
    fn a_crowd_fills_every_tile_and_the_rest_are_counted() {
        let pick = Picker::default().pick(&crowd(10), 8, Instant::now());
        assert_eq!(pick.tiles, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(pick.more, [9, 10]);
    }

    #[test]
    fn who_speaks_takes_the_place_of_the_one_quiet_the_longest() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let people = crowd(10);
        for (i, id) in [3, 1, 2, 4, 6, 5, 8, 7].into_iter().enumerate() {
            let _ = speaks(&mut picker, &people, 8, id, t + MS(2000 * i as u64));
        }
        // 3 spoke first of the eight, then 1.
        let nine = speaks(&mut picker, &people, 8, 9, t + MS(30_000));
        assert_eq!(nine.tiles, [1, 2, 9, 4, 5, 6, 7, 8]);
        assert_eq!(nine.more, [3, 10]);
        let ten = speaks(&mut picker, &people, 8, 10, t + MS(40_000));
        assert_eq!(ten.tiles, [10, 2, 9, 4, 5, 6, 7, 8]);
        assert_eq!(ten.more, [1, 3]);
    }

    #[test]
    fn a_tile_outlasts_the_silence_after_it() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let people = crowd(10);
        let _ = speaks(&mut picker, &people, 8, 9, t);
        let much_later = picker.pick(&people, 8, t + Duration::from_secs(600));
        assert!(much_later.tiles.contains(&9));
        assert_eq!(much_later.again_at, None, "silence changes nothing");
    }

    #[test]
    fn speech_was_heard_while_everyone_still_fit() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let _ = picker.pick(&crowd(3), 3, t);
        picker.hears(1, true, t);
        picker.hears(1, false, t + MS(2000));
        picker.hears(3, true, t + MS(3000));
        picker.hears(3, false, t + MS(5000));
        // A fourth comes and speaks: 2, who never did, makes room.
        let _ = picker.pick(&crowd(4), 3, t + MS(9000));
        let pick = speaks(&mut picker, &crowd(4), 3, 4, t + MS(10_000));
        assert_eq!(pick.tiles, [1, 4, 3]);
    }

    #[test]
    fn a_cough_brings_nobody_a_tile() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people = crowd(4);
        people[3].speaking = true;
        let begins = picker.pick(&people, 3, t);
        assert_eq!(begins.again_at, Some(t + SPOKE_FOR));
        people[3].speaking = false;
        let after = picker.pick(&people, 3, t + MS(300));
        assert_eq!(after.tiles, [1, 2, 3]);
        assert_eq!(after.again_at, None);
    }

    #[test]
    fn nobody_goes_in_the_middle_of_a_conversation() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people = crowd(3);
        for p in &mut people {
            p.speaking = true;
        }
        let _ = picker.pick(&people, 2, t);
        let all = picker.pick(&people, 2, t + MS(1000));
        assert_eq!(all.tiles, [1, 2], "all three speak: nobody is quieter");
        people[0].speaking = false;
        let stopped = t + MS(2000);
        let pause = picker.pick(&people, 2, stopped);
        assert_eq!(pause.tiles, [1, 2]);
        assert_eq!(pause.again_at, Some(stopped + STAYS_FOR));
        let then = picker.pick(&people, 2, stopped + STAYS_FOR);
        assert_eq!(then.tiles, [3, 2]);
        assert_eq!(then.again_at, None);
    }

    #[test]
    fn a_share_or_a_camera_that_comes_on_gets_a_tile() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people = crowd(6);
        let _ = picker.pick(&people, 4, t);
        people[4].sharing = true;
        assert_eq!(picker.pick(&people, 4, t).tiles, [1, 2, 3, 5]);
        people[5].camera = true;
        assert_eq!(picker.pick(&people, 4, t + MS(10)).tiles, [1, 2, 6, 5]);
    }

    #[test]
    fn a_sharer_is_never_the_one_to_go() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people = crowd(3);
        people[0].sharing = true;
        let _ = picker.pick(&people, 2, t);
        let pick = speaks(&mut picker, &people, 2, 3, t);
        assert_eq!(pick.tiles, [1, 3]);
        let alone = picker.pick(&people, 1, t + MS(9000));
        assert_eq!(alone.tiles, [1]);
    }

    #[test]
    fn a_smaller_window_keeps_who_was_heard_last_where_they_were() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let people = crowd(5);
        let _ = speaks(&mut picker, &people, 5, 4, t);
        let _ = speaks(&mut picker, &people, 5, 2, t + MS(2000));
        let small = picker.pick(&people, 3, t + MS(9000));
        assert_eq!(small.tiles, [1, 2, 4]);
        let wide = picker.pick(&people, 5, t + MS(9000));
        assert_eq!(wide.tiles, [1, 2, 4, 3, 5]);
    }

    #[test]
    fn who_leaves_makes_room_for_one_more() {
        let mut picker = Picker::default();
        let t = Instant::now();
        let mut people = crowd(4);
        let _ = picker.pick(&people, 3, t);
        people.remove(0);
        let pick = picker.pick(&people, 3, t);
        assert_eq!(pick.tiles, [2, 3, 4]);
        assert!(pick.more.is_empty());
    }
}
