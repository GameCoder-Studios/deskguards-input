//! Coalesces the hook's mouse moves into at most one `global-mousemove` per interval, and always delivers the
//! LAST position of a movement (trailing edge). A leading-edge throttle alone drops the final position whenever
//! the cursor stops inside the interval, which leaves the host's hover and click-through state one move stale;
//! that is what kept the old throttle short (every event is an IPC hop through the webview for a cursor move
//! anywhere on the desktop).
//!
//! The first move after a pause goes out at once. The worker blocks on the channel while the cursor is still, so
//! a still mouse costs nothing; moves sent while it holds off are drained to the newest. Dropping the coalescer
//! (its sender) ends the worker.

use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

type Position = (f64, f64);

pub(crate) struct MouseCoalescer {
    moves: Sender<Position>,
}

impl MouseCoalescer {
    /// Starts the worker that calls `emit` with the newest position, at most once per `interval`.
    pub(crate) fn spawn(interval: Duration, emit: impl Fn(f64, f64) + Send + 'static) -> Self {
        let (moves, received) = mpsc::channel();
        thread::Builder::new()
            .name("deskguards-mousemove".into())
            .spawn(move || run(&received, interval, emit))
            .expect("spawn the mouse-move coalescer");
        Self { moves }
    }

    /// Records a move without waiting on the emit, so the hook callback stays fast.
    pub(crate) fn push(&self, x: f64, y: f64) {
        // Fails only once the worker is gone, and then there is nobody to tell.
        let _ = self.moves.send((x, y));
    }
}

/// Waits for a move, takes the newest one queued behind it, emits it, then holds off one interval; whatever
/// arrives meanwhile is the next one emitted, which is the trailing edge.
fn run(received: &Receiver<Position>, interval: Duration, emit: impl Fn(f64, f64)) {
    while let Ok(mut newest) = received.recv() {
        while let Ok(later) = received.try_recv() {
            newest = later;
        }
        emit(newest.0, newest.1);
        thread::sleep(interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, Mutex},
        time::Instant,
    };

    const INTERVAL: Duration = Duration::from_millis(40);
    // Real threads and the real clock: margins are several intervals wide so a busy test machine cannot flake.
    const SETTLE: Duration = Duration::from_millis(200);

    fn recorder() -> (Arc<Mutex<Vec<(f64, f64, Instant)>>>, impl Fn(f64, f64) + Send + 'static) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        (seen, move |x, y| sink.lock().unwrap().push((x, y, Instant::now())))
    }

    #[test]
    fn the_first_move_after_a_pause_goes_out_at_once() {
        let (seen, emit) = recorder();
        let coalescer = MouseCoalescer::spawn(INTERVAL, emit);
        let pushed_at = Instant::now();
        coalescer.push(1.0, 2.0);
        thread::sleep(SETTLE);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].0, seen[0].1), (1.0, 2.0));
        assert!(seen[0].2.duration_since(pushed_at) < INTERVAL, "the leading move waited for the interval");
    }

    #[test]
    fn a_burst_inside_one_interval_delivers_the_first_and_the_last_position() {
        let (seen, emit) = recorder();
        let coalescer = MouseCoalescer::spawn(INTERVAL, emit);
        for step in 0..10 {
            coalescer.push(f64::from(step), 0.0);
        }
        thread::sleep(SETTLE);
        let xs: Vec<f64> = seen.lock().unwrap().iter().map(|e| e.0).collect();
        assert_eq!(xs.last(), Some(&9.0), "the final position must arrive");
        assert!(xs.len() <= 2, "a burst became {} events", xs.len());
    }

    #[test]
    fn a_long_movement_is_capped_at_one_event_per_interval_and_ends_on_its_last_position() {
        let (seen, emit) = recorder();
        let coalescer = MouseCoalescer::spawn(INTERVAL, emit);
        let moves = 100;
        let every = Duration::from_millis(4);
        let started = Instant::now();
        for step in 0..moves {
            coalescer.push(f64::from(step), 0.0);
            thread::sleep(every);
        }
        // Measured, not `every * moves`: Windows rounds a 4 ms sleep up to its ~15.6 ms timer tick.
        let spanned = started.elapsed() + INTERVAL;
        thread::sleep(SETTLE);
        let seen = seen.lock().unwrap();
        let cap = (spanned.as_millis() / INTERVAL.as_millis()) as usize + 1;
        assert!(seen.len() <= cap, "{} events over {:?}, cap {}", seen.len(), spanned, cap);
        assert_eq!(seen.last().map(|e| e.0), Some(f64::from(moves - 1)));
    }

    #[test]
    fn a_still_mouse_emits_nothing_and_dropping_stops_the_worker() {
        let (seen, emit) = recorder();
        let coalescer = MouseCoalescer::spawn(INTERVAL, emit);
        thread::sleep(SETTLE);
        assert!(seen.lock().unwrap().is_empty());
        drop(coalescer);
        // The worker held the only other reference to the recorder's sink; it is released once the thread exits.
        thread::sleep(SETTLE);
        assert_eq!(Arc::strong_count(&seen), 1, "the worker thread is still alive");
    }
}
