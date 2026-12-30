//! Shared retry policy for explicit GPU capacity refusals.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) const DEFAULT_SECONDS: u64 = 30;
pub(crate) const MIN_SECONDS: u64 = 5;
pub(crate) const MAX_SECONDS: u64 = 3600;
pub(crate) const MAX_ATTEMPTS: u32 = 100;
pub(crate) const CHOICES: [u64; 10] = [5, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Policy {
    pub enabled: bool,
    pub seconds: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            seconds: DEFAULT_SECONDS,
        }
    }
}

impl Policy {
    pub(crate) fn set_seconds(&mut self, seconds: u64) {
        self.seconds = seconds.clamp(MIN_SECONDS, MAX_SECONDS);
    }

    pub(crate) fn delay(&self) -> Option<Duration> {
        self.enabled.then(|| Duration::from_secs(self.seconds))
    }
}

/// Whole seconds still shown in a countdown, rounding any remainder up.
pub(crate) fn remaining_seconds(deadline: Instant, now: Instant) -> u64 {
    let remaining = deadline.saturating_duration_since(now);
    remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0)
}

/// Wait for a retry interval while remaining responsive to cancellation.
/// Returns `false` when the retry was cancelled before the deadline.
pub(crate) async fn wait(delay: Duration, cancel: &AtomicBool) -> bool {
    let deadline = Instant::now() + delay;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    !cancel.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_uses_one_default_and_clamp_for_every_retry_surface() {
        assert_eq!(
            Policy::default(),
            Policy {
                enabled: true,
                seconds: 30
            }
        );
        let mut policy = Policy::default();
        policy.set_seconds(1);
        assert_eq!(policy.seconds, 5);
        policy.set_seconds(10_000);
        assert_eq!(policy.seconds, 3600);
        policy.enabled = false;
        assert_eq!(policy.delay(), None);
    }

    #[test]
    fn countdown_rounds_partial_seconds_up() {
        let now = Instant::now();
        assert_eq!(remaining_seconds(now, now), 0);
        assert_eq!(remaining_seconds(now + Duration::from_millis(1), now), 1);
        assert_eq!(remaining_seconds(now + Duration::from_secs(30), now), 30);
    }
}
