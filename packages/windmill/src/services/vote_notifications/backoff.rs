// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! When a notification is sent again.

use std::time::Duration;

/// Delay before the second attempt.
pub(super) const BASE_DELAY: Duration = Duration::from_secs(1);
/// Longest delay between two attempts, also for a delay the endpoint asks for.
/// A notification waits for its next attempt as a task a worker holds without
/// acknowledging it, and the broker takes back a task held for too long
/// (RabbitMQ: 30 minutes by default), so the delay stays well below that.
pub(super) const MAX_DELAY: Duration = Duration::from_secs(5 * 60);

/// The delay after `attempts` failed attempts: exponential from
/// [`BASE_DELAY`], capped at [`MAX_DELAY`], then reduced by up to half by
/// `jitter` (0 to 1) so that notifications that failed together do not retry
/// together. A delay the endpoint asked for replaces the exponential one and
/// gets no jitter, but is never shorter than [`BASE_DELAY`]: an endpoint that
/// asks for no wait must not be sent a request on every poll.
pub(super) fn retry_delay(attempts: u32, requested: Option<Duration>, jitter: f64) -> Duration {
    if let Some(requested) = requested {
        return requested.clamp(BASE_DELAY, MAX_DELAY);
    }
    let exponent = attempts.saturating_sub(1).min(31);
    let delay = BASE_DELAY
        .checked_mul(1u32 << exponent)
        .unwrap_or(MAX_DELAY)
        .min(MAX_DELAY);
    delay.mul_f64(1.0 - jitter.clamp(0.0, 1.0) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requested_delay_stays_between_the_base_and_the_cap() {
        let requested = |secs| retry_delay(3, Some(Duration::from_secs(secs)), 1.0);
        assert_eq!(requested(0), BASE_DELAY);
        assert_eq!(requested(30), Duration::from_secs(30));
        assert_eq!(requested(86_400), MAX_DELAY);
    }

    #[test]
    fn grows_from_one_second_and_stops_at_the_cap() {
        assert_eq!(retry_delay(1, None, 0.0), Duration::from_secs(1));
        assert_eq!(retry_delay(2, None, 0.0), Duration::from_secs(2));
        assert_eq!(retry_delay(5, None, 0.0), Duration::from_secs(16));
        assert_eq!(retry_delay(11, None, 0.0), MAX_DELAY);
        assert_eq!(retry_delay(u32::MAX, None, 0.0), MAX_DELAY);
        assert_eq!(retry_delay(0, None, 0.0), Duration::from_secs(1));
    }

    #[test]
    fn jitter_takes_at_most_half() {
        assert_eq!(retry_delay(3, None, 1.0), Duration::from_secs(2));
        assert_eq!(retry_delay(3, None, 0.5), Duration::from_secs(3));
        assert_eq!(retry_delay(3, None, 7.0), Duration::from_secs(2));
    }

    #[test]
    fn a_requested_delay_wins_but_is_capped() {
        assert_eq!(
            retry_delay(1, Some(Duration::from_secs(30)), 1.0),
            Duration::from_secs(30)
        );
        assert_eq!(
            retry_delay(1, Some(Duration::from_secs(86_400)), 0.0),
            MAX_DELAY
        );
    }
}
