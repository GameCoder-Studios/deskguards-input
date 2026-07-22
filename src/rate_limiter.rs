use std::{collections::VecDeque, time::{Duration, Instant}};

/// True sliding-window rate limiter: at most `max_per_second` events are
/// allowed in *any* trailing 1-second span, not per fixed wall-clock second.
/// A fixed-window counter (reset every 1s of wall-clock) lets up to
/// `2 * max_per_second` events through across a window boundary; this
/// implementation tracks per-event timestamps so it can't be gamed that way.
pub struct SlidingWindowRateLimiter {
    max_per_second: u32,
    timestamps: VecDeque<Instant>,
}

impl SlidingWindowRateLimiter {
    const WINDOW: Duration = Duration::from_secs(1);

    pub fn new(max_per_second: u32) -> Self {
        Self { max_per_second, timestamps: VecDeque::new() }
    }

    /// Returns true and records `now` if under the cap for the trailing window; false (dropped) otherwise.
    pub fn allow(&mut self, now: Instant) -> bool {
        while let Some(&oldest) = self.timestamps.front() {
            if now.duration_since(oldest) >= Self::WINDOW {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }
        if self.timestamps.len() as u32 >= self.max_per_second {
            return false;
        }
        self.timestamps.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_cap_within_a_single_window() {
        let mut limiter = SlidingWindowRateLimiter::new(15);
        let base = Instant::now();
        let allowed = (0..15)
            .filter(|&i| limiter.allow(base + Duration::from_millis(i * 10)))
            .count();
        assert_eq!(allowed, 15);
    }

    #[test]
    fn blocks_the_16th_event_within_the_same_window() {
        let mut limiter = SlidingWindowRateLimiter::new(15);
        let base = Instant::now();
        for i in 0..15 {
            assert!(limiter.allow(base + Duration::from_millis(i * 10)));
        }
        assert!(!limiter.allow(base + Duration::from_millis(151)));
    }

    /// Regression: a burst straddling a wall-clock-second boundary must still be
    /// capped at 15 *within any real trailing 1s span* — a fixed-window counter
    /// (reset exactly at t=1000ms) would wrongly allow all 30 of these events
    /// since 15 land just before the boundary and 15 just after.
    #[test]
    fn caps_a_burst_straddling_a_second_boundary_at_the_true_sliding_window_limit() {
        let mut limiter = SlidingWindowRateLimiter::new(15);
        let base = Instant::now();
        let before_boundary = (0..15).map(|i| 850 + i * 10);
        let after_boundary = (0..15).map(|i| 1000 + i * 10);
        let allowed = before_boundary
            .chain(after_boundary)
            .filter(|&ms| limiter.allow(base + Duration::from_millis(ms)))
            .count();
        assert_eq!(allowed, 15);
    }

    #[test]
    fn allows_more_once_the_window_has_fully_elapsed() {
        let mut limiter = SlidingWindowRateLimiter::new(15);
        let base = Instant::now();
        for i in 0..15 {
            assert!(limiter.allow(base + Duration::from_millis(i * 10)));
        }
        assert!(limiter.allow(base + Duration::from_millis(1200)));
    }
}
