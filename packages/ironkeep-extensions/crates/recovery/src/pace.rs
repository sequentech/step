// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Answers that take the same time whoever they are about. Sending a message takes longer than not sending one, so whoever
//! asks for one waits until a fixed time is over in both cases.

use crate::settings::{Settings, Unreadable};
use std::time::Duration;
use tokio::time::Instant;

/// Milliseconds.
const USUAL: i64 = 3000;
const MOST: i64 = 15_000;

/// The time that an answer takes at least.
#[derive(Debug)]
pub struct Pace {
    begun: Instant,
    floor: Duration,
}

impl Pace {
    /// Begins now, with the usual time.
    pub fn usual() -> Self {
        Self::of(USUAL)
    }

    /// Begins now, with the time that a realm wants. Zero switches it off.
    pub fn read(settings: &impl Settings) -> Result<Self, Unreadable> {
        Ok(Self::of(settings.number("neutral-response-ms", USUAL, 0)?))
    }

    fn of(millis: i64) -> Self {
        let floor = Duration::from_millis(u64::try_from(millis.min(MOST)).unwrap_or(0));
        Self { begun: Instant::now(), floor }
    }

    /// Waits until the time is over.
    pub async fn keep(self) {
        let taken = self.begun.elapsed();
        if !self.floor.is_zero() && taken > self.floor {
            // The time tells something now.
            tracing::warn!(?taken, floor = ?self.floor, "an answer took longer than the time that all should take");
        }
        tokio::time::sleep_until(self.begun + self.floor).await;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::settings::tests::table;

    #[tokio::test(start_paused = true)]
    async fn answers_take_the_same_time() {
        for (setting, work, wanted) in
            [("", 10, 3000), ("500", 10, 500), ("0", 10, 10), ("99999", 1, 15_000), ("5", 9, 9)]
        {
            let start = Instant::now();
            let pace = Pace::read(&table(&[("neutral-response-ms", setting)])).unwrap();
            tokio::time::sleep(Duration::from_millis(work)).await;
            pace.keep().await;
            assert_eq!(start.elapsed(), Duration::from_millis(wanted), "{setting}");
        }
        assert!(Pace::read(&table(&[("neutral-response-ms", "-1")])).is_err());
    }
}
