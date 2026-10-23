use std::{
    sync::{Mutex, PoisonError},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::rate_limiter::SlidingWindowRateLimiter;

/// Where an input action came from. The game never needs it for combat; it lets a windowed instance accept
/// gamepad presses only while focused, and keeps a log line readable.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InputSource {
    Keyboard,
    Mouse,
    Gamepad,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputActionPayload {
    pub action: &'static str,
    pub source: InputSource,
    /// Wall-clock ms (Unix epoch) captured when the rate limiter admitted this
    /// press — NOT when the consumer happens to process the IPC event. A
    /// consumer that timestamps its own event log should stamp from this value
    /// instead of its own clock, since IPC delivery can lag and bunch up admits
    /// that were really evenly spaced.
    pub timestamp_ms: u64,
}

/// The one door every input action goes through: keys, clicks and gamepad presses share ONE rate limiter,
/// because the server flags the combined stream (`BattleLogValidator.exceedsInputRate`), not each source.
pub struct InputSink {
    limiter: Mutex<SlidingWindowRateLimiter>,
    emit: Box<dyn Fn(InputActionPayload) + Send + Sync>,
}

impl InputSink {
    pub fn new(max_per_second: u32, emit: impl Fn(InputActionPayload) + Send + Sync + 'static) -> Self {
        Self { limiter: Mutex::new(SlidingWindowRateLimiter::new(max_per_second)), emit: Box::new(emit) }
    }

    /// Emits the action unless the shared cap is reached; returns whether it was emitted. Admit, stamp and emit
    /// all happen under the lock: with two admitting threads (rdev, gamepad) a stamp taken after the unlock could
    /// land out of order, and the server's input-rate check reads the stamps in order at exactly this cap.
    pub fn submit(&self, action: &'static str, source: InputSource) -> bool {
        let mut limiter = self.limiter.lock().unwrap_or_else(PoisonError::into_inner);
        if !limiter.allow(Instant::now()) {
            return false;
        }
        (self.emit)(InputActionPayload { action, source, timestamp_ms: wall_clock_now_ms() });
        true
    }
}

/// Wall-clock milliseconds since the Unix epoch — comparable to JS `Date.now()`
/// on the same machine, unlike `Instant` (monotonic-only, no epoch meaning).
fn wall_clock_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn recording_sink(cap: u32) -> (InputSink, Arc<Mutex<Vec<InputActionPayload>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = Arc::clone(&seen);
        (InputSink::new(cap, move |payload| sink_seen.lock().unwrap().push(payload)), seen)
    }

    #[test]
    fn keyboard_and_gamepad_share_one_cap() {
        let (sink, seen) = recording_sink(15);
        let admitted = (0..20)
            .filter(|i| sink.submit("normal", if i % 2 == 0 { InputSource::Keyboard } else { InputSource::Gamepad }))
            .count();
        assert_eq!(admitted, 15);
        assert_eq!(seen.lock().unwrap().len(), 15);
    }

    #[test]
    fn payload_carries_action_and_source() {
        let (sink, seen) = recording_sink(15);
        sink.submit("complete", InputSource::Gamepad);
        let payload = seen.lock().unwrap()[0].clone();
        assert_eq!((payload.action, payload.source), ("complete", InputSource::Gamepad));
        assert!(payload.timestamp_ms > 0);
    }

    #[test]
    fn source_serializes_lowercase_for_the_renderer() {
        let json = serde_json::to_value(InputActionPayload { action: "normal", source: InputSource::Gamepad, timestamp_ms: 1 }).unwrap();
        assert_eq!(json["source"], "gamepad");
        assert_eq!(json["timestampMs"], 1);
    }
}
