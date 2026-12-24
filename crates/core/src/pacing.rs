// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! When an interface draws again without a change of the terminal, or waits with one: the blinking
//! of the cursor, and the most frames a second for output.

use std::time::{Duration, Instant};

/// How soon after an input output still counts as its echo, which gets its frame at once.
const ECHO: Duration = Duration::from_millis(150);
/// Between the steps of a cursor that fades.
const FADE: Duration = Duration::from_millis(33);

/// The cursor of a terminal that blinks.
#[derive(Clone, Copy, Debug)]
pub struct Blink {
    since: Instant,
}

impl Blink {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self { since: now }
    }

    /// The user typed, the cursor moved or the terminal got the focus: the cursor shows, and
    /// blinks from its start.
    pub fn wake(&mut self, now: Instant) {
        self.since = now;
    }

    /// Whether the cursor hides at `now`, and how long that stays so. It shows for `half` and
    /// hides as long, and stays after `rest`, unless that is zero: a cursor that blinks in a
    /// terminal nobody uses only costs power.
    #[must_use]
    pub fn hides(&self, now: Instant, half: Duration, rest: Duration) -> (bool, Option<Duration>) {
        let passed = now.saturating_duration_since(self.since);
        let rests = !rest.is_zero() && passed >= rest;
        if half.is_zero() || rests {
            return (false, None);
        }
        let turns = passed.as_nanos() / half.as_nanos();
        let into = Duration::from_nanos((passed.as_nanos() % half.as_nanos()) as u64);
        let mut next = half.saturating_sub(into);
        if !rest.is_zero() {
            next = next.min(rest.saturating_sub(passed));
        }
        (turns % 2 == 1, Some(next))
    }

    /// How far a cursor shows at `now` that fades out and in again instead, from 1 to 0, and how
    /// long until its next step. It takes as long for that as one that blinks, and rests as well.
    #[must_use]
    pub fn fades(&self, now: Instant, half: Duration, rest: Duration) -> (f64, Option<Duration>) {
        let (_, next) = self.hides(now, half, rest);
        if next.is_none() {
            return (1.0, None);
        }
        let passed = now.saturating_duration_since(self.since).as_secs_f64();
        let turn = std::f64::consts::PI * passed / half.as_secs_f64();
        (0.5 + 0.5 * turn.cos(), Some(FADE))
    }
}

/// Keeps the frames for output to a number a second. Input gets its frame at once, and so does
/// its echo.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pace {
    input: Option<Instant>,
    frame: Option<Instant>,
}

impl Pace {
    /// The user did something, whose echo is to show at once.
    pub fn input(&mut self, now: Instant) {
        self.input = Some(now);
    }

    /// How long a frame for output has to wait, with at most `rate` of them a second, or any
    /// number with 0. Nothing means that it comes now, which this notes.
    pub fn wait(&mut self, now: Instant, rate: i32) -> Option<Duration> {
        let typed = self
            .input
            .is_some_and(|input| now.saturating_duration_since(input) < ECHO);
        let rate = u32::try_from(rate).unwrap_or(0);
        let between = Duration::from_secs(1).checked_div(rate).unwrap_or_default();
        let left = self
            .frame
            .filter(|_| !typed)
            .map(|frame| between.saturating_sub(now.saturating_duration_since(frame)))
            .filter(|left| !left.is_zero());
        if left.is_none() {
            self.frame = Some(now);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Duration = Duration::from_millis(500);
    const REST: Duration = Duration::from_millis(2300);

    fn after(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn a_cursor_blinks_and_then_rests() {
        let start = Instant::now();
        let blink = Blink::new(start);
        let at = |milliseconds| blink.hides(start + after(milliseconds), HALF, REST);
        assert_eq!(at(0), (false, Some(HALF)));
        assert_eq!(at(400), (false, Some(after(100))));
        assert_eq!(at(500), (true, Some(HALF)));
        assert_eq!(at(1100), (false, Some(after(400))));
        // The rest comes before the next turn.
        assert_eq!(at(2200), (false, Some(after(100))));
        assert_eq!(at(2300), (false, None));
        assert_eq!(at(9900), (false, None));
    }

    #[test]
    fn a_cursor_without_a_rest_blinks_on() {
        let start = Instant::now();
        let blink = Blink::new(start);
        let late = start + after(60 * 60 * 1000 + 500);
        assert_eq!(blink.hides(late, HALF, Duration::ZERO), (true, Some(HALF)));
        assert_eq!(
            blink.hides(late, Duration::ZERO, REST),
            (false, None),
            "no blinking at all"
        );
        assert_eq!(
            blink.hides(late, Duration::ZERO, Duration::ZERO),
            (false, None),
            "nor without a rest"
        );
    }

    #[test]
    fn a_cursor_fades_out_and_in_and_then_rests() {
        let start = Instant::now();
        let blink = Blink::new(start);
        let at = |milliseconds| blink.fades(start + after(milliseconds), HALF, REST);
        let near = |(shown, next): (f64, Option<Duration>), wanted: f64| {
            assert!((shown - wanted).abs() < 0.001, "{shown} for {wanted}");
            assert_eq!(next, Some(FADE));
        };
        near(at(0), 1.0);
        near(at(250), 0.5);
        near(at(500), 0.0);
        near(at(1000), 1.0);
        assert_eq!(at(2300), (1.0, None));
        assert_eq!(
            blink.fades(start + HALF, Duration::ZERO, REST),
            (1.0, None),
            "no blinking at all"
        );
    }

    #[test]
    fn a_key_shows_the_cursor_again() {
        let start = Instant::now();
        let mut blink = Blink::new(start);
        let typed = start + after(700);
        assert!(blink.hides(typed, HALF, REST).0);
        blink.wake(typed);
        assert_eq!(blink.hides(typed, HALF, REST), (false, Some(HALF)));
    }

    #[test]
    fn output_waits_for_the_next_frame_of_its_rate() {
        let start = Instant::now();
        let mut pace = Pace::default();
        assert_eq!(pace.wait(start, 10), None, "the first frame");
        assert_eq!(pace.wait(start + after(30), 10), Some(after(70)));
        assert_eq!(pace.wait(start + after(100), 10), None);
        // Counted from the frame that came, not from the one that had to wait.
        assert_eq!(pace.wait(start + after(150), 10), Some(after(50)));
        assert_eq!(pace.wait(start + after(150), 0), None, "no limit");
    }

    #[test]
    fn an_echo_does_not_wait() {
        let start = Instant::now();
        let mut pace = Pace::default();
        assert_eq!(pace.wait(start, 1), None);
        pace.input(start + after(10));
        assert_eq!(pace.wait(start + after(20), 1), None);
        assert_eq!(pace.wait(start + after(200), 1), Some(after(820)));
    }
}
