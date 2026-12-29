use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const QUIET_SECONDS: f64 = 3.;
const MAX_GAP: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub ticks: u64,
    pub frequency: u64,
    pub read: u64,
    pub written: u64,
    pub transfers: u32,
    pub queue: u32,
}

#[derive(Clone, Copy, Default)]
pub struct Rate {
    pub read: u64,
    pub written: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Sampling,
    Unavailable,
    Busy,
    Settling,
    Idle,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sampling => "Measuring",
            Self::Unavailable => "Unknown",
            Self::Busy => "Busy",
            Self::Settling => "Settling",
            Self::Idle => "Idle",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::Sampling => "Collecting fresh physical disk samples.",
            Self::Unavailable => {
                "Live disk counters are unavailable or stale. Keep the drive connected."
            }
            Self::Busy => "Transfers or pending I/O detected. Leave the device connected.",
            Self::Settling => {
                "Waiting for three continuous seconds without transfers or queued I/O."
            }
            Self::Idle => {
                "No recent transfers detected. Only unplug after Windows approves removal."
            }
        }
    }
}

#[derive(Default, Clone)]
pub struct Activity {
    last: Option<(Sample, Instant)>,
    quiet: f64,
    phase: Phase,
    pub recent: VecDeque<Rate>,
}

impl Activity {
    pub fn phase(&self) -> Phase {
        if self.last.is_some_and(|(_, at)| at.elapsed() > MAX_GAP) {
            Phase::Unavailable
        } else {
            self.phase
        }
    }

    pub fn queue(&self) -> Option<u32> {
        self.last
            .filter(|(_, at)| at.elapsed() <= MAX_GAP)
            .map(|(s, _)| s.queue)
    }

    pub fn rate(&self) -> Option<Rate> {
        self.recent
            .back()
            .copied()
            .filter(|_| self.phase() != Phase::Unavailable)
    }

    pub fn update(&mut self, sample: Option<Sample>) {
        let Some(next) = sample.filter(|s| s.frequency != 0) else {
            *self = Self {
                phase: Phase::Unavailable,
                ..Self::default()
            };
            return;
        };
        let now = Instant::now();
        let previous = self.last.replace((next, now));
        let valid = previous.and_then(|(old, at)| {
            // Raw WMI counters are cumulative. Never interpret a reset, missed
            // interval or duplicate provider timestamp as a period of idleness.
            let ticks = next.ticks.checked_sub(old.ticks)?;
            let elapsed = ticks as f64 / next.frequency as f64;
            let read = next.read.checked_sub(old.read)?;
            let written = next.written.checked_sub(old.written)?;
            let completed = next.transfers.checked_sub(old.transfers)?;
            (now.duration_since(at) <= MAX_GAP
                && old.frequency == next.frequency
                && elapsed > 0.
                && elapsed <= MAX_GAP.as_secs_f64())
            .then_some((elapsed, read, written, completed, old.queue))
        });
        let Some((seconds, read, written, completed, previous_queue)) = valid else {
            self.recent.clear();
            self.quiet = 0.;
            self.phase = if next.queue > 0 {
                Phase::Busy
            } else {
                Phase::Sampling
            };
            return;
        };
        if self.recent.len() == 60 {
            self.recent.pop_front();
        }
        self.recent.push_back(Rate {
            read: (read as f64 / seconds).round() as u64,
            written: (written as f64 / seconds).round() as u64,
        });
        if read > 0 || written > 0 || completed > 0 || next.queue > 0 || previous_queue > 0 {
            self.quiet = 0.;
            self.phase = Phase::Busy;
        } else {
            self.quiet += seconds;
            self.phase = if self.quiet >= QUIET_SECONDS {
                Phase::Idle
            } else {
                Phase::Settling
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_rates_use_provider_time_and_require_continuous_quiet() {
        let mut activity = Activity::default();
        let mut sample = Sample {
            frequency: 1000,
            ..Sample::default()
        };
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Sampling);
        sample.ticks = 500;
        sample.written = 48;
        sample.read = 12;
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Busy);
        assert_eq!(activity.rate().unwrap().written, 96);
        assert_eq!(activity.rate().unwrap().read, 24);
        for phase in [Phase::Settling, Phase::Settling, Phase::Idle] {
            sample.ticks += 1000;
            activity.update(Some(sample));
            assert_eq!(activity.phase(), phase);
        }
        sample.ticks += 1000;
        sample.queue = 1;
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Busy);
        sample.queue = 0;
        sample.ticks += 1000;
        sample.transfers += 1;
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Busy);
    }

    #[test]
    fn stale_missing_and_reset_counters_cannot_imply_idle() {
        let mut activity = Activity::default();
        let mut sample = Sample {
            frequency: 1,
            written: 200,
            ..Sample::default()
        };
        activity.update(Some(sample));
        sample.ticks += 3;
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Idle);
        activity.last.as_mut().unwrap().1 -= MAX_GAP + Duration::from_secs(1);
        assert_eq!(activity.phase(), Phase::Unavailable);
        sample.ticks += 1;
        activity.update(Some(sample));
        sample.ticks += 3;
        sample.written = 0;
        activity.update(Some(sample));
        assert_eq!(activity.phase(), Phase::Sampling);
        activity.update(Some(sample));
        assert!(activity.rate().is_none());
        activity.update(None);
        assert_eq!(activity.phase(), Phase::Unavailable);
    }
}
