use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const WINDOW: Duration = Duration::from_secs(5 * 60);
pub(crate) const STEP: Duration = Duration::from_secs(1);
const LIMIT: usize = (WINDOW.as_secs() / STEP.as_secs() + 1) as usize;

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub at: Instant,
    pub down: u64,
    pub up: u64,
}

#[derive(Clone, Default)]
pub(crate) struct SpeedHistory(Arc<Mutex<VecDeque<Sample>>>);

impl SpeedHistory {
    pub fn record(&self, at: Instant, down: u64, up: u64) {
        let mut samples = self.0.lock().unwrap();
        while samples
            .front()
            .is_some_and(|point| at.saturating_duration_since(point.at) > WINDOW)
            || samples.len() >= LIMIT
        {
            samples.pop_front();
        }
        samples.push_back(Sample { at, down, up });
    }

    pub fn recent(&self, now: Instant) -> Vec<Sample> {
        self.within(now, WINDOW)
    }

    pub fn within(&self, now: Instant, window: Duration) -> Vec<Sample> {
        let samples = self.0.lock().unwrap();
        let start =
            samples.partition_point(|point| now.saturating_duration_since(point.at) > window);
        samples.range(start..).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_recent_samples_and_preserves_measured_zeroes() {
        let history = SpeedHistory::default();
        let start = Instant::now();
        history.record(start, 120, 0);
        let now = start + WINDOW + STEP;
        history.record(now, 0, 0);
        let points = history.recent(now);
        assert_eq!(points.len(), 1);
        assert_eq!((points[0].down, points[0].up), (0, 0));
        for _ in 0..LIMIT + 10 {
            history.record(now, 0, 0);
        }
        assert_eq!(history.recent(now).len(), LIMIT);
        assert!(history.recent(now + WINDOW + STEP).is_empty());
    }
}
