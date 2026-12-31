//! Time in a stream: staying close to live, and which moment a picture shows.

use std::collections::VecDeque;

/// Further behind than this, play a little faster.
const LATE: f64 = 1.5;
/// Caught up again.
const FINE: f64 = 0.7;
/// Too far for that: jump.
const LOST: f64 = 5.0;
const FASTER: f64 = 1.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    Rate(f64),
    Jump,
}

/// What to do when this many seconds are waiting to be played.
pub fn pace(behind: f64, rate: f64) -> Pace {
    if behind > LOST {
        Pace::Jump
    } else if behind > LATE || (rate > 1.0 && behind > FINE) {
        Pace::Rate(FASTER)
    } else {
        Pace::Rate(1.0)
    }
}

/// Knows when each part of the stream was filmed.
#[derive(Default)]
pub struct Clock {
    /// Position in the stream (s) and capture time (Unix ms), oldest first.
    marks: VecDeque<(f64, f64)>,
}

impl Clock {
    pub fn mark(&mut self, start: f64, capture: f64) {
        // Half a second apart is plenty, unless the recording jumps in time.
        let near = self
            .marks
            .back()
            .is_some_and(|(s, c)| start - s < 0.5 && ((capture - c) - (start - s) * 1000.0).abs() < 250.0);
        if !near {
            self.marks.push_back((start, capture));
        }
        if self.marks.len() > 600 {
            self.marks.pop_front();
        }
    }

    pub fn at(&self, time: f64) -> Option<f64> {
        let (start, capture) = self.marks.iter().rev().find(|(s, _)| *s <= time + 0.01).or(self.marks.front())?;
        Some(capture + (time - start) * 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_up_gently_then_jumps() {
        assert_eq!(pace(0.4, 1.0), Pace::Rate(1.0));
        assert_eq!(pace(1.6, 1.0), Pace::Rate(1.1));
        assert_eq!(pace(1.0, 1.1), Pace::Rate(1.1), "goes on until it is caught up");
        assert_eq!(pace(1.0, 1.0), Pace::Rate(1.0));
        assert_eq!(pace(6.0, 1.1), Pace::Jump);
    }

    #[test]
    fn clock_follows_gaps_in_a_recording() {
        let mut clock = Clock::default();
        assert_eq!(clock.at(0.0), None);
        clock.mark(0.0, 1_000.0);
        clock.mark(0.1, 1_100.0);
        clock.mark(0.2, 61_200.0);
        assert_eq!(clock.at(0.1), Some(1_100.0));
        assert_eq!(clock.at(0.25), Some(61_250.0));
    }
}
