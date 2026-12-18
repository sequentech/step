// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! When a notification is sent again.

use std::time::Duration;

/// Shortest delay before an attempt is repeated.
pub(super) const BASE_DELAY: Duration = Duration::from_secs(1);
/// Longest delay between two attempts, also for a delay the endpoint asks
/// for.
pub(super) const MAX_DELAY: Duration = Duration::from_secs(15 * 60);

/// The delay before the next attempt of a notification `age` old: as long
/// as its age, between [`BASE_DELAY`] and [`MAX_DELAY`], so that the delays
/// double from one attempt to the next without counting the attempts. It is
/// then reduced by up to half by `jitter` (0 to 1), so that notifications
/// that failed together do not retry together. A longer delay the endpoint
/// asked for wins, capped at [`MAX_DELAY`].
///
/// The review sends the notifications whose time has come, so an attempt
/// goes out with its first review after the delay.
pub(super) fn retry_delay(age: Duration, requested: Option<Duration>, jitter: f64) -> Duration {
    let delay = age
        .clamp(BASE_DELAY, MAX_DELAY)
        .mul_f64(1.0 - jitter.clamp(0.0, 1.0) / 2.0)
        .max(BASE_DELAY);
    match requested {
        Some(requested) => delay.max(requested.min(MAX_DELAY)),
        None => delay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn as_long_as_the_age_from_one_second_to_the_cap() {
        assert_eq!(retry_delay(Duration::ZERO, None, 0.0), BASE_DELAY);
        assert_eq!(retry_delay(secs(1), None, 0.0), secs(1));
        assert_eq!(retry_delay(secs(40), None, 0.0), secs(40));
        assert_eq!(retry_delay(secs(3600), None, 0.0), MAX_DELAY);
    }

    #[test]
    fn jitter_takes_at_most_half_and_never_goes_below_the_base() {
        assert_eq!(retry_delay(secs(40), None, 1.0), secs(20));
        assert_eq!(retry_delay(secs(40), None, 0.5), secs(30));
        assert_eq!(retry_delay(secs(40), None, 7.0), secs(20));
        assert_eq!(retry_delay(secs(1), None, 1.0), BASE_DELAY);
    }

    #[test]
    fn a_longer_requested_delay_wins_but_is_capped() {
        assert_eq!(retry_delay(secs(2), Some(secs(30)), 1.0), secs(30));
        assert_eq!(retry_delay(secs(600), Some(secs(30)), 0.0), secs(600));
        assert_eq!(retry_delay(secs(2), Some(secs(86_400)), 0.0), MAX_DELAY);
        assert_eq!(retry_delay(secs(2), Some(Duration::ZERO), 0.0), secs(2));
    }

    #[test]
    fn the_attempts_after_a_vote_roughly_double() {
        let mut age = Duration::ZERO;
        let mut delays = Vec::new();
        for _ in 0..6 {
            let delay = retry_delay(age, None, 0.0);
            delays.push(delay.as_secs());
            age += delay;
        }
        assert_eq!(delays, [1, 1, 2, 4, 8, 16]);
    }
}
