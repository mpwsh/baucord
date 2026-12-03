//! A recording's transcript (1.6.0): what each speaker said and when,
//! made into turns, and written as JSON (everything, for programs and
//! LLMs), plain text (one line per turn) and `WebVTT` (captions to play
//! against the recording).
//!
//! Sans-IO and model-free: [`crate::recorder::transcribe`] hands in
//! [`Piece`]s (one transcribed stretch of one speaker, with its words'
//! times on the recording's clock), this builds the [`Transcript`].
//! What it decides:
//!
//! - **Turns.** A speaker's next piece joins their turn when it starts
//!   within [`TURN_GAP_MS`] of it and nobody else began a turn in
//!   between; otherwise it is a new turn. Turns are ordered by start.
//! - **Overlaps.** Two turns of different speakers whose times cross
//!   overlap by the length they share; each turn lists the turns it
//!   overlaps and by how much, so a reader never works it out.

use std::collections::HashMap;
use std::fmt::Write as _;

use protocol::{ClientId, UserId};
use serde::Serialize;

/// A pause this long (or another speaker starting) ends a turn.
pub const TURN_GAP_MS: u64 = 1_000;

/// The format's name and version, at the top of the JSON.
pub const FORMAT: &str = "baucord-transcript";
pub const VERSION: u32 = 1;

/// One transcribed stretch of one speaker: a segment the voice detector
/// closed, on the recording's clock.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub speaker: ClientId,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Each word and its start and end, on the recording's clock.
    pub words: Vec<(String, u64, u64)>,
}

/// Who was in the recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub client: ClientId,
    pub name: String,
    pub user_id: UserId,
}

/// What the transcript says about its recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub rec_id: u64,
    pub server: String,
    pub channel: String,
    /// Unix milliseconds.
    pub started_at: u64,
    pub duration_ms: u64,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Transcript {
    pub format: &'static str,
    pub version: u32,
    pub recording: Recording,
    pub participants: Vec<Participant>,
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Recording {
    pub id: u64,
    pub server: String,
    pub channel: String,
    /// RFC 3339, UTC.
    pub started_at: String,
    pub duration_ms: u64,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Participant {
    pub name: String,
    pub user_id: String,
    /// Milliseconds of their turns, end to end.
    pub spoke_ms: u64,
    pub turns: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Turn {
    pub id: usize,
    pub speaker: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub overlaps: Vec<Overlap>,
    /// `[word, start_ms, end_ms]`.
    pub words: Vec<(String, u64, u64)>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Overlap {
    pub turn: usize,
    pub ms: u64,
}

impl Transcript {
    /// The transcript of `pieces`, said by `speakers`. A piece whose
    /// speaker is not listed is kept under "someone".
    ///
    /// # Panics
    ///
    /// Never: a turn is only extended right after checking one exists.
    #[must_use]
    pub fn build(about: &About, speakers: &[Speaker], pieces: Vec<Piece>) -> Self {
        let name_of: HashMap<ClientId, &Speaker> = speakers.iter().map(|s| (s.client, s)).collect();
        let mut pieces: Vec<Piece> = pieces
            .into_iter()
            .filter(|p| !p.text.trim().is_empty())
            .collect();
        pieces.sort_by_key(|p| (p.start_ms, p.speaker));

        // Turns, in start order, by client.
        let mut turns: Vec<(ClientId, Turn)> = Vec::new();
        for p in pieces {
            let joins = turns
                .last()
                .is_some_and(|(who, t)| *who == p.speaker && p.start_ms <= t.end_ms + TURN_GAP_MS);
            if joins {
                let (_, t) = turns.last_mut().expect("checked");
                t.end_ms = t.end_ms.max(p.end_ms);
                t.text.push(' ');
                t.text.push_str(p.text.trim());
                t.words.extend(p.words);
            } else {
                let speaker = name_of
                    .get(&p.speaker)
                    .map_or_else(|| "someone".to_string(), |s| s.name.clone());
                turns.push((
                    p.speaker,
                    Turn {
                        id: turns.len() + 1,
                        speaker,
                        start_ms: p.start_ms,
                        end_ms: p.end_ms,
                        text: p.text.trim().to_string(),
                        overlaps: Vec::new(),
                        words: p.words,
                    },
                ));
            }
        }

        // Overlaps: turns are in start order, so only those starting
        // before this one ends can cross it.
        for i in 0..turns.len() {
            for j in i + 1..turns.len() {
                if turns[j].1.start_ms >= turns[i].1.end_ms {
                    break;
                }
                if turns[j].0 == turns[i].0 {
                    continue;
                }
                let ms = turns[i].1.end_ms.min(turns[j].1.end_ms) - turns[j].1.start_ms;
                if ms == 0 {
                    continue;
                }
                let (a, b) = (turns[i].1.id, turns[j].1.id);
                turns[i].1.overlaps.push(Overlap { turn: b, ms });
                turns[j].1.overlaps.push(Overlap { turn: a, ms });
            }
        }

        let participants = speakers
            .iter()
            .map(|s| {
                let theirs = turns.iter().filter(|(c, _)| *c == s.client);
                Participant {
                    name: s.name.clone(),
                    user_id: s.user_id.iter().fold(String::new(), |mut hex, b| {
                        let _ = write!(hex, "{b:02x}");
                        hex
                    }),
                    spoke_ms: theirs.clone().map(|(_, t)| t.end_ms - t.start_ms).sum(),
                    turns: theirs.count(),
                }
            })
            .collect();
        Self {
            format: FORMAT,
            version: VERSION,
            recording: Recording {
                id: about.rec_id,
                server: about.server.clone(),
                channel: about.channel.clone(),
                started_at: rfc3339(about.started_at),
                duration_ms: about.duration_ms,
                model: about.model.clone(),
            },
            participants,
            turns: turns.into_iter().map(|(_, t)| t).collect(),
        }
    }

    /// The JSON, pretty-printed but with each word on one line.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// One line per turn, `[h:mm:ss] name: text`, with "(over …)" when
    /// it began while someone else was talking.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{} — {}, {}\n\n",
            self.recording.channel,
            self.recording.started_at,
            protocol::recording::clock_label(self.recording.duration_ms)
        );
        for t in &self.turns {
            let over: Vec<&str> = t
                .overlaps
                .iter()
                .filter_map(|o| self.turns.get(o.turn - 1))
                .filter(|other| other.start_ms < t.start_ms)
                .map(|other| other.speaker.as_str())
                .collect();
            let _ = write!(out, "[{}] {}", clock(t.start_ms), t.speaker);
            if !over.is_empty() {
                let _ = write!(out, " (over {})", over.join(", "));
            }
            let _ = writeln!(out, ": {}", t.text);
        }
        out
    }

    /// `WebVTT`: a cue per turn, the speaker in a voice tag. Cues may
    /// overlap, as the speech did.
    #[must_use]
    pub fn to_vtt(&self) -> String {
        let mut out = String::from("WEBVTT\n");
        for t in &self.turns {
            let _ = write!(
                out,
                "\n{}\n{} --> {}\n<v {}>{}</v>\n",
                t.id,
                vtt_time(t.start_ms),
                vtt_time(t.end_ms.max(t.start_ms + 1)),
                vtt_escape(&t.speaker),
                vtt_escape(&t.text)
            );
        }
        out
    }
}

/// `h:mm:ss` from the start.
fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// `hh:mm:ss.mmm`, `WebVTT`'s cue time.
fn vtt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        ms % 1000
    )
}

/// What `WebVTT` cue text may not hold as is.
fn vtt_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace("-->", "--&gt;")
}

/// Unix milliseconds as RFC 3339, UTC.
fn rfc3339(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(String::new, |t| {
            t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        About {
            rec_id: 7,
            server: "Los Conos".into(),
            channel: "Faceit".into(),
            started_at: 1_796_331_840_000,
            duration_ms: 90_000,
            model: "parakeet".into(),
        }
    }

    fn speakers() -> Vec<Speaker> {
        ["bauuu", "baultersonJr", "ChichoV3"]
            .iter()
            .enumerate()
            .map(|(i, n)| Speaker {
                client: i as u64 + 1,
                name: (*n).to_string(),
                user_id: [i as u8 + 1; 32],
            })
            .collect()
    }

    fn piece(speaker: ClientId, start_ms: u64, end_ms: u64, text: &str) -> Piece {
        Piece {
            speaker,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: vec![(text.to_string(), start_ms, end_ms)],
        }
    }

    #[test]
    fn talking_over_each_other_is_spelled_out() {
        let t = Transcript::build(
            &about(),
            &speakers(),
            vec![
                piece(1, 70_400, 72_900, "guys what do you want to do"),
                piece(2, 71_600, 73_000, "im going to sleep"),
                piece(3, 73_100, 74_000, "lets play cs"),
            ],
        );
        assert_eq!(t.turns.len(), 3);
        assert_eq!(t.turns[0].overlaps, vec![Overlap { turn: 2, ms: 1_300 }]);
        assert_eq!(t.turns[1].overlaps, vec![Overlap { turn: 1, ms: 1_300 }]);
        assert!(t.turns[2].overlaps.is_empty());
        let text = t.to_text();
        assert!(
            text.contains("[0:01:10] bauuu: guys what do you want to do\n"),
            "{text}"
        );
        assert!(
            text.contains("[0:01:11] baultersonJr (over bauuu): im going to sleep\n"),
            "{text}"
        );
        assert!(
            text.contains("[0:01:13] ChichoV3: lets play cs\n"),
            "{text}"
        );
    }

    #[test]
    fn a_short_pause_keeps_a_turn_and_an_interjection_ends_it() {
        let t = Transcript::build(
            &about(),
            &speakers(),
            vec![
                piece(1, 0, 2_000, "first"),
                piece(1, 2_800, 4_000, "still me"),
                piece(2, 4_500, 5_000, "yeah"),
                piece(1, 5_200, 6_000, "and then"),
                piece(1, 8_000, 9_000, "later"),
            ],
        );
        let said: Vec<(&str, &str)> = t
            .turns
            .iter()
            .map(|t| (t.speaker.as_str(), t.text.as_str()))
            .collect();
        assert_eq!(
            said,
            vec![
                ("bauuu", "first still me"),
                ("baultersonJr", "yeah"),
                ("bauuu", "and then"),
                ("bauuu", "later"),
            ]
        );
        assert_eq!(t.turns[0].words.len(), 2);
    }

    #[test]
    fn participants_count_their_time_and_the_silent_are_listed() {
        let t = Transcript::build(
            &about(),
            &speakers(),
            vec![piece(1, 0, 2_000, "a"), piece(1, 5_000, 6_500, "b")],
        );
        assert_eq!(t.participants[0].spoke_ms, 3_500);
        assert_eq!(t.participants[0].turns, 2);
        assert_eq!(t.participants[2].turns, 0);
        assert_eq!(t.participants[0].user_id, "01".repeat(32));
    }

    #[test]
    fn empty_pieces_and_strangers() {
        let t = Transcript::build(
            &about(),
            &speakers(),
            vec![piece(1, 0, 500, "  "), piece(99, 1_000, 2_000, "who")],
        );
        assert_eq!(t.turns.len(), 1);
        assert_eq!(t.turns[0].speaker, "someone");
        assert_eq!(t.turns[0].id, 1);
    }

    #[test]
    fn the_json_has_the_documented_shape() {
        let t = Transcript::build(&about(), &speakers(), vec![piece(1, 70_400, 72_900, "hi")]);
        let v: serde_json::Value = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(v["format"], "baucord-transcript");
        assert_eq!(v["version"], 1);
        assert_eq!(v["recording"]["channel"], "Faceit");
        assert_eq!(v["recording"]["started_at"], "2026-12-03T21:04:00Z");
        assert_eq!(
            v["turns"][0]["words"][0],
            serde_json::json!(["hi", 70_400, 72_900])
        );
    }

    #[test]
    fn captions_are_valid_webvtt() {
        let t = Transcript::build(
            &about(),
            &speakers(),
            vec![piece(1, 3_723_004, 3_725_000, "a <b> & c --> d")],
        );
        let vtt = t.to_vtt();
        assert!(vtt.starts_with("WEBVTT\n"));
        assert!(vtt.contains("01:02:03.004 --> 01:02:05.000\n"), "{vtt}");
        assert!(
            vtt.contains("<v bauuu>a &lt;b&gt; &amp; c --&gt; d</v>"),
            "{vtt}"
        );
    }
}
