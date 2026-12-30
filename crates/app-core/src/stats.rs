//! Stats view-model helpers shared by every shell.

/// RTT → status color bucket (green / amber / red), same thresholds as
/// the FLTK sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyGrade {
    Good,
    Fair,
    Bad,
}

#[must_use]
pub fn latency_grade(rtt_ms: f64) -> LatencyGrade {
    if rtt_ms < 80.0 {
        LatencyGrade::Good
    } else if rtt_ms < 150.0 {
        LatencyGrade::Fair
    } else {
        LatencyGrade::Bad
    }
}

/// A round trip in whole milliseconds, as shown: `<1` for a server in
/// the same room.
#[must_use]
pub fn rtt_ms(rtt_ms: f64) -> String {
    if rtt_ms < 1.0 {
        "<1".to_string()
    } else {
        format!("{rtt_ms:.0}")
    }
}

/// Viewer-toolbar smoothing: ring of the last N encoded frame sizes.
#[derive(Default)]
pub struct FrameRing {
    ring: [u64; 10],
    idx: usize,
}

impl FrameRing {
    pub fn push(&mut self, bytes: u64) {
        self.ring[self.idx] = bytes;
        self.idx = (self.idx + 1) % self.ring.len();
    }

    #[must_use]
    pub fn avg_kb(&self) -> f32 {
        self.ring.iter().sum::<u64>() as f32 / self.ring.len() as f32 / 1024.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_grades_match_thresholds() {
        assert_eq!(latency_grade(20.0), LatencyGrade::Good);
        assert_eq!(latency_grade(100.0), LatencyGrade::Fair);
        assert_eq!(latency_grade(200.0), LatencyGrade::Bad);
    }

    #[test]
    fn a_round_trip_shows_whole_milliseconds() {
        assert_eq!(rtt_ms(0.4), "<1");
        assert_eq!(rtt_ms(23.4), "23");
    }
}
