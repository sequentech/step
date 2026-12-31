// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a voter can start a new ballot in an election: the rule the voting
//! portal applies to decide whether a voter still has an election to vote in,
//! and that vote notifications apply, as of a vote's time, to decide whether
//! that vote finished the voter. The server checks grace periods when a ballot
//! is submitted; this rule does not.

use crate::ballot::{
    AreaPresentation, ElectionEventStatus, ElectionStatus, PeriodDates,
    VotingStatus,
};
use crate::types::hasura::core::VotingChannels;
use chrono::{DateTime, Utc};

/// The statuses of the channels the rule reads, of an election or of its
/// election event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelStatuses {
    pub online: VotingStatus,
    pub kiosk: VotingStatus,
    pub early_voting: VotingStatus,
}

impl ChannelStatuses {
    /// An election's statuses as they are now.
    pub fn of_election(status: &ElectionStatus) -> Self {
        ChannelStatuses {
            online: status.voting_status,
            kiosk: status.kiosk_voting_status,
            early_voting: status.early_voting_status,
        }
    }

    /// An election event's statuses as they are now.
    pub fn of_event(status: &ElectionEventStatus) -> Self {
        ChannelStatuses {
            online: status.voting_status,
            kiosk: status.kiosk_voting_status,
            early_voting: status.early_voting_status,
        }
    }

    /// An election's statuses as they were at `at` (see [`status_at`]).
    pub fn of_election_at(status: &ElectionStatus, at: DateTime<Utc>) -> Self {
        ChannelStatuses {
            online: status_at(
                &status.voting_period_dates,
                status.voting_status,
                at,
            ),
            kiosk: status_at(
                &status.kiosk_voting_period_dates,
                status.kiosk_voting_status,
                at,
            ),
            early_voting: status_at(
                &status.early_voting_period_dates,
                status.early_voting_status,
                at,
            ),
        }
    }

    /// An election event's statuses as they were at `at` (see
    /// [`status_at`]).
    pub fn of_event_at(
        status: &ElectionEventStatus,
        at: DateTime<Utc>,
    ) -> Self {
        ChannelStatuses {
            online: status_at(
                &status.voting_period_dates,
                status.voting_status,
                at,
            ),
            kiosk: status_at(
                &status.kiosk_voting_period_dates,
                status.kiosk_voting_status,
                at,
            ),
            early_voting: status_at(
                &status.early_voting_period_dates,
                status.early_voting_status,
                at,
            ),
        }
    }
}

/// The status a channel had at `at`: the one set by the latest change
/// recorded in `dates` at or before `at`, or not started when none was. A
/// channel with no change recorded is taken to have had its `current` status
/// all along.
///
/// `dates` keeps only the first and the last time each status was set, so a
/// channel paused or reopened more than once is approximated: between the
/// first and the last pause, for example, it reads as paused.
pub fn status_at(
    dates: &PeriodDates,
    current: VotingStatus,
    at: DateTime<Utc>,
) -> VotingStatus {
    let changes = [
        (dates.first_started_at, VotingStatus::OPEN),
        (dates.last_started_at, VotingStatus::OPEN),
        (dates.first_paused_at, VotingStatus::PAUSED),
        (dates.last_paused_at, VotingStatus::PAUSED),
        (dates.first_stopped_at, VotingStatus::CLOSED),
        (dates.last_stopped_at, VotingStatus::CLOSED),
    ];
    if changes.iter().all(|(time, _)| time.is_none()) {
        return current;
    }
    changes
        .iter()
        .filter_map(|(time, status)| time.map(|time| (time, *status)))
        .filter(|(time, _)| *time <= at)
        .max_by_key(|(time, _)| *time)
        .map_or(VotingStatus::NOT_STARTED, |(_, status)| status)
}

/// Whether a new ballot can be started in an election whose channels have
/// the `election` statuses, in an election event with the `event` statuses.
/// A kiosk needs the kiosk channel open in both. Otherwise the online
/// channel must be allowed and open in both, or, before it starts, early
/// voting must be open in both for an area that allows it.
pub fn is_open_for_voting(
    election: &ChannelStatuses,
    event: &ChannelStatuses,
    channels: Option<&VotingChannels>,
    early_voting_area: bool,
    is_kiosk: bool,
) -> bool {
    use VotingStatus::{NOT_STARTED, OPEN};
    if is_kiosk {
        return channels.and_then(|channels| channels.kiosk) != Some(false)
            && election.kiosk == OPEN
            && event.kiosk == OPEN;
    }
    if channels.and_then(|channels| channels.online) == Some(false) {
        return false;
    }
    (election.online == OPEN && event.online == OPEN)
        || (election.online == NOT_STARTED
            && early_voting_area
            && election.early_voting == OPEN
            && event.early_voting == OPEN)
}

/// Whether the area of an area presentation allows early voting.
pub fn is_early_voting_area(presentation: Option<&AreaPresentation>) -> bool {
    presentation.is_some_and(AreaPresentation::is_early_voting)
}

/// Whether a new ballot can be started in the election now.
pub fn is_election_open_for_voting(
    election: &ElectionStatus,
    event: &ElectionEventStatus,
    channels: Option<&VotingChannels>,
    area: Option<&AreaPresentation>,
    is_kiosk: bool,
) -> bool {
    is_open_for_voting(
        &ChannelStatuses::of_election(election),
        &ChannelStatuses::of_event(event),
        channels,
        is_early_voting_area(area),
        is_kiosk,
    )
}

/// Whether a new ballot could be started in the election at `at`, from the
/// changes of status its dates record (see [`status_at`]).
pub fn was_election_open_for_voting_at(
    election: &ElectionStatus,
    event: &ElectionEventStatus,
    channels: Option<&VotingChannels>,
    area: Option<&AreaPresentation>,
    is_kiosk: bool,
    at: DateTime<Utc>,
) -> bool {
    is_open_for_voting(
        &ChannelStatuses::of_election_at(election, at),
        &ChannelStatuses::of_event_at(event, at),
        channels,
        is_early_voting_area(area),
        is_kiosk,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ballot::EarlyVotingPolicy;
    use chrono::Duration;
    use VotingStatus::{CLOSED, NOT_STARTED, OPEN, PAUSED};

    const ALL: [VotingStatus; 4] = [OPEN, CLOSED, PAUSED, NOT_STARTED];

    fn statuses(online: VotingStatus) -> ChannelStatuses {
        ChannelStatuses {
            online,
            kiosk: NOT_STARTED,
            early_voting: NOT_STARTED,
        }
    }

    fn channels(online: Option<bool>, kiosk: Option<bool>) -> VotingChannels {
        VotingChannels {
            online,
            kiosk,
            telephone: None,
            paper: None,
            early_voting: None,
        }
    }

    // The cases of the voting portal's VotingAvailability.test.ts, whose
    // stub mirrors this rule.

    #[test]
    fn online_voting_respects_the_election_status() {
        for status in ALL {
            assert_eq!(
                is_open_for_voting(
                    &statuses(status),
                    &statuses(OPEN),
                    None,
                    false,
                    false
                ),
                status == OPEN
            );
        }
    }

    #[test]
    fn kiosk_voting_respects_its_own_status() {
        for status in ALL {
            let election = ChannelStatuses {
                kiosk: status,
                ..statuses(OPEN)
            };
            let event = ChannelStatuses {
                kiosk: OPEN,
                ..statuses(OPEN)
            };
            assert_eq!(
                is_open_for_voting(&election, &event, None, false, true),
                status == OPEN
            );
        }
    }

    #[test]
    fn kiosk_voting_works_while_online_voting_is_closed() {
        let open_kiosk = ChannelStatuses {
            kiosk: OPEN,
            ..statuses(CLOSED)
        };
        assert!(is_open_for_voting(
            &open_kiosk,
            &open_kiosk,
            None,
            false,
            true
        ));
    }

    #[test]
    fn early_voting_requires_an_eligible_area() {
        let early = ChannelStatuses {
            early_voting: OPEN,
            ..statuses(NOT_STARTED)
        };
        for eligible in [false, true] {
            assert_eq!(
                is_open_for_voting(&early, &early, None, eligible, false),
                eligible
            );
        }
    }

    #[test]
    fn early_voting_cannot_reopen_a_closed_or_paused_online_status() {
        for status in [CLOSED, PAUSED] {
            let election = ChannelStatuses {
                early_voting: OPEN,
                ..statuses(status)
            };
            let event = ChannelStatuses {
                early_voting: OPEN,
                ..statuses(NOT_STARTED)
            };
            assert!(!is_open_for_voting(&election, &event, None, true, false));
        }
    }

    #[test]
    fn a_disabled_channel_is_closed() {
        let open = ChannelStatuses {
            kiosk: OPEN,
            ..statuses(OPEN)
        };
        let online_off = channels(Some(false), None);
        assert!(!is_open_for_voting(
            &open,
            &open,
            Some(&online_off),
            false,
            false
        ));
        assert!(is_open_for_voting(
            &open,
            &open,
            Some(&online_off),
            false,
            true
        ));
        let kiosk_off = channels(None, Some(false));
        assert!(!is_open_for_voting(
            &open,
            &open,
            Some(&kiosk_off),
            false,
            true
        ));
        assert!(is_open_for_voting(
            &open,
            &open,
            Some(&kiosk_off),
            false,
            false
        ));
    }

    #[test]
    fn the_event_must_be_open_too() {
        for status in ALL {
            assert_eq!(
                is_open_for_voting(
                    &statuses(OPEN),
                    &statuses(status),
                    None,
                    false,
                    false
                ),
                status == OPEN
            );
        }
    }

    #[test]
    fn a_closed_event_blocks_a_new_ballot() {
        let open = ChannelStatuses {
            online: OPEN,
            kiosk: OPEN,
            early_voting: OPEN,
        };
        let closed = ChannelStatuses {
            online: CLOSED,
            kiosk: CLOSED,
            early_voting: CLOSED,
        };
        for is_kiosk in [false, true] {
            assert!(!is_open_for_voting(&open, &closed, None, true, is_kiosk));
        }
    }

    #[test]
    fn telephone_voting_opens_no_browser_channel() {
        let election = ElectionStatus {
            telephone_voting_status: OPEN,
            ..Default::default()
        };
        let event = ElectionEventStatus {
            telephone_voting_status: OPEN,
            ..Default::default()
        };
        for is_kiosk in [false, true] {
            assert!(!is_election_open_for_voting(
                &election, &event, None, None, is_kiosk
            ));
        }
    }

    #[test]
    fn a_missing_status_is_closed() {
        assert!(!is_election_open_for_voting(
            &ElectionStatus::default(),
            &ElectionEventStatus::default(),
            None,
            None,
            false
        ));
    }

    #[test]
    fn an_area_allows_early_voting_only_when_it_says_so() {
        let allows = AreaPresentation {
            allow_early_voting: Some(EarlyVotingPolicy::AllowEarlyVoting),
            ..Default::default()
        };
        assert!(is_early_voting_area(Some(&allows)));
        assert!(!is_early_voting_area(Some(&AreaPresentation::default())));
        assert!(!is_early_voting_area(None));
    }

    fn time(minutes: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::minutes(minutes)
    }

    #[test]
    fn a_status_is_read_from_the_last_change_before_the_time() {
        // Opened at 10, paused at 20, opened again at 30, closed at 40.
        let dates = PeriodDates {
            first_started_at: Some(time(10)),
            last_started_at: Some(time(30)),
            first_paused_at: Some(time(20)),
            last_paused_at: Some(time(20)),
            first_stopped_at: Some(time(40)),
            last_stopped_at: Some(time(40)),
        };
        assert_eq!(status_at(&dates, CLOSED, time(5)), NOT_STARTED);
        assert_eq!(status_at(&dates, CLOSED, time(10)), OPEN);
        assert_eq!(status_at(&dates, CLOSED, time(25)), PAUSED);
        assert_eq!(status_at(&dates, CLOSED, time(35)), OPEN);
        assert_eq!(status_at(&dates, CLOSED, time(45)), CLOSED);
        // A channel with no change recorded has its current status.
        assert_eq!(status_at(&PeriodDates::default(), OPEN, time(5)), OPEN);
        assert_eq!(
            status_at(&PeriodDates::default(), NOT_STARTED, time(5)),
            NOT_STARTED
        );
    }

    #[test]
    fn an_election_is_read_as_it_was_at_the_time() {
        // The event opened at 0; the election opened at 10 and closed at 40.
        let event = ElectionEventStatus {
            voting_status: OPEN,
            voting_period_dates: PeriodDates {
                first_started_at: Some(time(0)),
                last_started_at: Some(time(0)),
                ..Default::default()
            },
            ..Default::default()
        };
        let election = ElectionStatus {
            voting_status: CLOSED,
            voting_period_dates: PeriodDates {
                first_started_at: Some(time(10)),
                last_started_at: Some(time(10)),
                first_stopped_at: Some(time(40)),
                last_stopped_at: Some(time(40)),
                ..Default::default()
            },
            ..Default::default()
        };
        let open_at = |minutes| {
            was_election_open_for_voting_at(
                &election,
                &event,
                None,
                None,
                false,
                time(minutes),
            )
        };
        assert!(!open_at(5));
        assert!(open_at(10));
        assert!(open_at(39));
        assert!(!open_at(40));
        assert!(!is_election_open_for_voting(
            &election, &event, None, None, false
        ));
        // The kiosk channel reads its own dates: none, so its status now.
        assert!(!was_election_open_for_voting_at(
            &election,
            &event,
            None,
            None,
            true,
            time(20)
        ));
    }
}
