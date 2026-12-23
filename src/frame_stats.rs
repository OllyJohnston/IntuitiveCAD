//! Rolling frame-time statistics for the on-screen readout and performance checks.

use std::collections::VecDeque;
use std::time::Duration;

/// Summary of the frames currently held by [`FrameStats`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSummary {
    pub fps: f64,
    pub mean: Duration,
    pub worst: Duration,
}

/// Keeps the most recent frame intervals, discarding the oldest beyond its capacity.
pub struct FrameStats {
    intervals: VecDeque<Duration>,
    capacity: usize,
}

impl FrameStats {
    pub fn new(capacity: usize) -> Self {
        Self {
            intervals: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn record(&mut self, interval: Duration) {
        if self.intervals.len() == self.capacity {
            self.intervals.pop_front();
        }
        self.intervals.push_back(interval);
    }

    pub fn clear(&mut self) {
        self.intervals.clear();
    }

    pub fn summary(&self) -> Option<FrameSummary> {
        let worst = *self.intervals.iter().max()?;
        let mean = self.intervals.iter().sum::<Duration>() / self.intervals.len() as u32;
        Some(FrameSummary {
            fps: 1.0 / mean.as_secs_f64(),
            mean,
            worst,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn has_no_summary_before_any_frame() {
        assert_eq!(FrameStats::new(4).summary(), None);
    }

    #[test]
    fn summarises_mean_fps_and_worst_frame() {
        let mut stats = FrameStats::new(4);
        for interval in [8 * MS, 8 * MS, 8 * MS, 16 * MS] {
            stats.record(interval);
        }
        let summary = stats.summary().expect("frames were recorded");
        assert_eq!(summary.mean, 10 * MS);
        assert_eq!(summary.worst, 16 * MS);
        assert!((summary.fps - 100.0).abs() < 1e-9);
    }

    #[test]
    fn forgets_frames_older_than_its_capacity() {
        let mut stats = FrameStats::new(2);
        for interval in [500 * MS, 10 * MS, 10 * MS] {
            stats.record(interval);
        }
        assert_eq!(
            stats.summary().expect("frames were recorded").worst,
            10 * MS
        );
    }

    #[test]
    fn clear_discards_history() {
        let mut stats = FrameStats::new(2);
        stats.record(MS);
        stats.clear();
        assert_eq!(stats.summary(), None);
    }
}
