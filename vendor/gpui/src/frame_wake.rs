//! VEIL patch (see `VEIL_PATCHES.md`): lets a platform frame clock sleep while no window
//! needs a frame.
//!
//! Upstream, the Windows vsync thread invalidates every window on every vblank, and each
//! window then finds nothing to draw. At 60-144 Hz that costs about 2 % of a core while
//! the app is idle. Here every window reports whether its frame did any work
//! ([`frame_done`]); after [`IDLE_FRAMES_BEFORE_SLEEP`] idle frames in a row the clock
//! waits in [`sleep_while_idle`] until something asks for a frame ([`wake`]): a view
//! notified, a window refreshed, a next-frame callback, or platform input.
//!
//! Platforms that do not call [`sleep_while_idle`] are unaffected: the other functions only
//! touch atomics.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Consecutive idle frames (summed over windows) before the frame clock sleeps.
pub(crate) const IDLE_FRAMES_BEFORE_SLEEP: u32 = 8;

static IDLE_FRAMES: AtomicU32 = AtomicU32::new(0);
static SLEEPING: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());
static WAKE: Condvar = Condvar::new();

/// Something needs a frame soon: resets the idle count and wakes a sleeping frame clock.
/// Cheap when the clock is awake (two atomic operations); callable from any thread.
pub(crate) fn wake() {
    IDLE_FRAMES.store(0, Ordering::SeqCst);
    if SLEEPING.load(Ordering::SeqCst) {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        WAKE.notify_all();
    }
}

/// A window finished handling a frame request; `busy` when it drew, presented or ran
/// next-frame callbacks.
pub(crate) fn frame_done(busy: bool) {
    if busy {
        IDLE_FRAMES.store(0, Ordering::SeqCst);
    } else {
        IDLE_FRAMES.fetch_add(1, Ordering::SeqCst);
    }
}

/// Frame clock side: returns immediately while frames are needed; otherwise blocks until
/// [`wake`] or `timeout`. Returns `true` when frames are needed (the caller ticks) and
/// `false` on timeout while still idle (the caller does its periodic checks and comes back).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn sleep_while_idle(timeout: Duration) -> bool {
    if IDLE_FRAMES.load(Ordering::SeqCst) < IDLE_FRAMES_BEFORE_SLEEP {
        return true;
    }
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    SLEEPING.store(true, Ordering::SeqCst);
    // Re-check under the lock: a `wake` that ran before SLEEPING was set reset the count
    // (and did not notify); one that runs after it blocks on LOCK until we wait.
    let (guard, _) = WAKE
        .wait_timeout_while(guard, timeout, |_| IDLE_FRAMES.load(Ordering::SeqCst) >= IDLE_FRAMES_BEFORE_SLEEP)
        .unwrap_or_else(|e| e.into_inner());
    SLEEPING.store(false, Ordering::SeqCst);
    drop(guard);
    IDLE_FRAMES.load(Ordering::SeqCst) < IDLE_FRAMES_BEFORE_SLEEP
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    // One test: the state is process-wide.
    #[test]
    fn sleeps_when_idle_and_wakes_on_request() {
        wake();
        assert!(sleep_while_idle(Duration::from_secs(5)), "fresh state needs frames");
        for _ in 0..IDLE_FRAMES_BEFORE_SLEEP {
            frame_done(false);
        }
        let started = Instant::now();
        assert!(!sleep_while_idle(Duration::from_millis(50)), "idle: times out");
        assert!(started.elapsed() >= Duration::from_millis(45));

        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            wake();
        });
        let started = Instant::now();
        assert!(sleep_while_idle(Duration::from_secs(5)), "woken");
        assert!(started.elapsed() < Duration::from_secs(4));
        waker.join().unwrap();

        frame_done(true);
        assert!(sleep_while_idle(Duration::from_secs(5)), "busy frame keeps it awake");
    }
}
