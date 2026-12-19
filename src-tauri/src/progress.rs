//! Sends a copy's progress to the window while it runs.
//!
//! The core reports after every file, which for small files is hundreds of
//! thousands of times a second: far more than the window can show. So a
//! report goes out at most every [`EVERY`], plus the last one, through the
//! `Channel` the frontend passed with its command. A window that is gone no
//! longer listens, which is not the copy's problem: send errors are
//! ignored.

use samml_manifest::ImportProgress;
use std::time::{Duration, Instant};
use tauri::ipc::Channel;

/// The shortest time between two reports.
pub const EVERY: Duration = Duration::from_millis(100);

/// The progress callback for a copy, sending to `channel`.
pub fn to_channel(channel: Channel<ImportProgress>) -> impl FnMut(&ImportProgress) {
    let mut throttle = Throttle::default();
    move |progress| {
        if throttle.due(Instant::now(), progress) {
            let _ = channel.send(progress.clone());
        }
    }
}

/// Decides which reports go out.
#[derive(Debug, Default)]
struct Throttle {
    last: Option<Instant>,
}

impl Throttle {
    /// True for the first report, the last one, and any that comes at least
    /// [`EVERY`] after the last one sent.
    fn due(&mut self, now: Instant, progress: &ImportProgress) -> bool {
        let finished = progress.files_done >= progress.files_total;
        let waited = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= EVERY);
        if finished || waited {
            self.last = Some(now);
        }
        finished || waited
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(files_done: usize) -> ImportProgress {
        ImportProgress {
            files_done,
            files_total: 10,
            bytes_done: files_done as u64 * 100,
            bytes_total: 1_000,
        }
    }

    #[test]
    fn reports_go_out_at_most_every_interval_and_the_last_always() {
        let start = Instant::now();
        let mut throttle = Throttle::default();

        assert!(throttle.due(start, &after(1)), "the first one goes out");
        assert!(!throttle.due(start + EVERY / 2, &after(2)));
        assert!(!throttle.due(start + EVERY - Duration::from_millis(1), &after(3)));
        assert!(throttle.due(start + EVERY, &after(4)));
        assert!(!throttle.due(start + EVERY + Duration::from_millis(1), &after(5)));
        assert!(
            throttle.due(start + EVERY + Duration::from_millis(2), &after(10)),
            "the last one goes out however soon it comes"
        );
    }
}
