//! Long work the window can watch and stop (spec CQ-02, UX-04).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The work was stopped by the user; its result is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

/// Shared by the work and the window.
#[derive(Clone, Debug, Default)]
pub struct Job {
    cancelled: Arc<AtomicBool>,
    /// Thousandths done.
    done: Arc<AtomicU32>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// From 0 to 1.
    pub fn done(&self) -> f32 {
        self.done.load(Ordering::Relaxed) as f32 / 1000.
    }

    /// Report how far the work is, and learn whether to go on.
    pub fn step(&self, done: f32) -> Result<(), Cancelled> {
        self.done
            .store((done.clamp(0., 1.) * 1000.) as u32, Ordering::Relaxed);
        self.check()
    }

    pub fn check(&self) -> Result<(), Cancelled> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_sees_the_progress_and_stops_the_work() {
        let job = Job::default();
        let window = job.clone();
        assert_eq!(job.step(0.25), Ok(()));
        assert_eq!(window.done(), 0.25);
        window.cancel();
        assert_eq!(job.step(0.5), Err(Cancelled));
        assert_eq!(job.check(), Err(Cancelled));
    }
}
