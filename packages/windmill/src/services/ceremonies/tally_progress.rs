// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::weight_batches::{contest_weight_batches, session_weight_batches};
use anyhow::Result;
use b3::messages::{
    artifact::Plaintexts, message::Message, statement::StatementType, trusted_board::BoardEntry,
};
use sequent_core::types::{
    ceremonies::{TallyElection, TallyElectionStatus},
    hasura::core::{TallySession, TallySessionContest},
};
use std::collections::{HashMap, HashSet};
use tracing::{event, instrument, Level};

#[instrument(skip_all)]
fn get_session_ids_by_type<M: BoardEntry>(messages: &[M], kind: StatementType) -> Vec<i64> {
    let mut plaintext_batch_ids: Vec<i64> = messages
        .iter()
        .map(|message| {
            if kind == message.kind() {
                message.batch() as i64
            } else {
                -1i64
            }
        })
        .filter(|value| *value > -1)
        .collect();
    plaintext_batch_ids.sort_by_key(|id| id.clone());
    plaintext_batch_ids.dedup();
    plaintext_batch_ids
}

#[instrument(skip_all, ret)]
pub fn generate_tally_progress<M: BoardEntry>(
    tally_session: &TallySession,
    tally_session_contest: &[TallySessionContest],
    messages: &[M],
    agreed_plaintexts: &[&Message],
) -> Result<Vec<TallyElection>> {
    // The batches of each election, each counted once.
    let mut complete_map: HashMap<String, HashSet<i64>> = HashMap::new();
    let all_election_ids: HashSet<String> = tally_session
        .election_ids
        .clone()
        .unwrap_or(vec![])
        .into_iter()
        .collect();
    let weight_batches =
        session_weight_batches(&tally_session.configuration.clone().unwrap_or_default())?;
    for contest in tally_session_contest {
        // Every batch the area owns, not just the first. Under weighting the
        // batch at `session_id` is not posted at all when no voter has an odd
        // weight, so keying progress on it alone would leave a tally that has
        // already published its results sitting at 0%.
        // The batch counts below come from deduplicated message lists, so this
        // must be deduplicated too or progress can never reach its target.
        complete_map
            .entry(contest.election_id.clone())
            .or_default()
            .extend(
                contest_weight_batches(contest, weight_batches)?
                    .into_iter()
                    .map(|(batch, _)| batch),
            );
    }
    // A batch whose results still wait for trustee signatures isn't finished.
    let finished_batch_ids: HashSet<i64> = agreed_plaintexts
        .iter()
        .map(|message| message.statement.get_batch_number() as i64)
        .collect();

    let decrypting_batch_ids: HashSet<i64> =
        get_session_ids_by_type(messages, StatementType::DecryptionFactors)
            .into_iter()
            .filter(|value| !finished_batch_ids.contains(value))
            .collect();

    let mixing_batch_ids: HashSet<i64> = get_session_ids_by_type(messages, StatementType::Mix)
        .into_iter()
        .filter(|value| {
            !finished_batch_ids.contains(value) && !decrypting_batch_ids.contains(value)
        })
        .collect();

    let mut tally_elections_status: Vec<TallyElection> = complete_map
        .iter()
        .map(|(key, election_batch_ids)| {
            // How many of the election's batches are in each state. Both
            // sides are sets, so this is the size of their intersection.
            let count_in = |state: &HashSet<i64>| {
                election_batch_ids
                    .iter()
                    .filter(|value| state.contains(value))
                    .count()
            };
            let num_finished_contests = count_in(&finished_batch_ids);
            let num_decrypting_contests = count_in(&decrypting_batch_ids);
            let num_mixing_contests = count_in(&mixing_batch_ids);
            let total = election_batch_ids.len();
            let mut progress: f64 = 100.0
                * (0.2 * (num_mixing_contests as f64)
                    + 0.4 * (num_decrypting_contests as f64)
                    + (num_finished_contests as f64))
                / (total as f64);
            // clamp values to 0-100
            progress = progress.min(100.0).max(0.0);
            let new_status = if num_finished_contests >= total {
                TallyElectionStatus::SUCCESS
            } else if num_decrypting_contests == 0 && num_mixing_contests > 0 {
                TallyElectionStatus::MIXING
            } else if num_decrypting_contests > 0 {
                TallyElectionStatus::DECRYPTING
            } else {
                TallyElectionStatus::WAITING
            };

            TallyElection {
                election_id: key.clone(),
                status: new_status,
                progress,
            }
        })
        .collect();
    // take into consideration that some elections might not have an assigned area
    let existing_election_ids: HashSet<String> = complete_map.into_keys().collect();
    let missing_elements: Vec<String> = all_election_ids
        .difference(&existing_election_ids)
        .cloned()
        .collect();
    for missing_election_id in missing_elements {
        tally_elections_status.push(TallyElection {
            election_id: missing_election_id.clone(),
            status: TallyElectionStatus::SUCCESS,
            progress: 100.0,
        });
    }
    tally_elections_status.sort_by_key(|status| status.election_id.clone());
    Ok(tally_elections_status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::weight_batches::test_messages::board_message;
    use sequent_core::types::hasura::core::TallySessionConfiguration;

    /// `generate_tally_progress` as it was, with a list and a linear
    /// `contains` for every set.
    fn progress_with_lists(
        tally_session: &TallySession,
        tally_session_contest: &[TallySessionContest],
        messages: &Vec<Message>,
        agreed_plaintexts: &[&Message],
    ) -> Vec<TallyElection> {
        let mut complete_map: HashMap<String, Vec<i64>> = HashMap::new();
        let all_election_ids: HashSet<String> = tally_session
            .election_ids
            .clone()
            .unwrap_or(vec![])
            .into_iter()
            .collect();
        let weight_batches =
            session_weight_batches(&tally_session.configuration.clone().unwrap_or_default())
                .unwrap();
        for contest in tally_session_contest {
            let mut batch_ids = complete_map
                .get(&contest.election_id)
                .map(|v| v.clone())
                .unwrap_or(vec![]);
            batch_ids.extend(
                contest_weight_batches(contest, weight_batches)
                    .unwrap()
                    .into_iter()
                    .map(|(batch, _)| batch),
            );
            batch_ids.sort_unstable();
            batch_ids.dedup();
            complete_map.insert(contest.election_id.clone(), batch_ids.clone());
        }
        let mut finished_batch_ids: Vec<i64> = agreed_plaintexts
            .iter()
            .map(|message| message.statement.get_batch_number() as i64)
            .collect();
        finished_batch_ids.sort_unstable();
        finished_batch_ids.dedup();
        let decrypting_batch_ids: Vec<i64> =
            get_session_ids_by_type(messages, StatementType::DecryptionFactors)
                .into_iter()
                .filter(|value| !finished_batch_ids.contains(&value))
                .collect();
        let mixing_batch_ids: Vec<i64> = get_session_ids_by_type(messages, StatementType::Mix)
            .into_iter()
            .filter(|value| {
                !finished_batch_ids.contains(&value) && !decrypting_batch_ids.contains(&value)
            })
            .collect();
        let mut tally_elections_status: Vec<TallyElection> = complete_map
            .iter()
            .map(|(key, election_batch_ids)| {
                let count = |ids: &Vec<i64>| {
                    ids.iter()
                        .filter(|value| election_batch_ids.contains(value))
                        .count()
                };
                let num_finished_contests = count(&finished_batch_ids);
                let num_decrypting_contests = count(&decrypting_batch_ids);
                let num_mixing_contests = count(&mixing_batch_ids);
                let total = election_batch_ids.len();
                let progress: f64 = (100.0
                    * (0.2 * (num_mixing_contests as f64)
                        + 0.4 * (num_decrypting_contests as f64)
                        + (num_finished_contests as f64))
                    / (total as f64))
                    .min(100.0)
                    .max(0.0);
                let status = if num_finished_contests >= total {
                    TallyElectionStatus::SUCCESS
                } else if num_decrypting_contests == 0 && num_mixing_contests > 0 {
                    TallyElectionStatus::MIXING
                } else if num_decrypting_contests > 0 {
                    TallyElectionStatus::DECRYPTING
                } else {
                    TallyElectionStatus::WAITING
                };
                TallyElection {
                    election_id: key.clone(),
                    status,
                    progress,
                }
            })
            .collect();
        let existing: HashSet<String> = complete_map.into_keys().collect();
        for missing in all_election_ids.difference(&existing) {
            tally_elections_status.push(TallyElection {
                election_id: missing.clone(),
                status: TallyElectionStatus::SUCCESS,
                progress: 100.0,
            });
        }
        tally_elections_status.sort_by_key(|status| status.election_id.clone());
        tally_elections_status
    }

    fn session(election_ids: &[&str]) -> TallySession {
        TallySession {
            id: "session".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            election_ids: Some(election_ids.iter().map(|id| id.to_string()).collect()),
            area_ids: None,
            is_execution_completed: false,
            keys_ceremony_id: "keys".to_string(),
            execution_status: None,
            threshold: 1,
            configuration: Some(TallySessionConfiguration::default()),
            tally_type: None,
            permission_label: None,
        }
    }

    fn session_contest(election_id: &str, session_id: i32) -> TallySessionContest {
        TallySessionContest {
            id: format!("{election_id}-{session_id}"),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            area_id: format!("area-{session_id}"),
            contest_id: None,
            session_id,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            tally_session_id: "session".to_string(),
            election_id: election_id.to_string(),
        }
    }

    fn as_json(progress: &[TallyElection]) -> serde_json::Value {
        serde_json::to_value(progress).unwrap()
    }

    #[test]
    fn progress_matches_the_list_implementation() {
        let tally_session = session(&["e1", "e2", "e3", "e4"]);
        // e1: batches 1..=6, batch 2 named twice; e2: batches 10..=12;
        // e3: batch 20, nothing posted; e4 has no contest at all
        let mut contests: Vec<TallySessionContest> =
            (1..=6).map(|batch| session_contest("e1", batch)).collect();
        contests.push(session_contest("e1", 2));
        contests.extend((10..=12).map(|batch| session_contest("e2", batch)));
        contests.push(session_contest("e3", 20));
        let messages = vec![
            board_message(StatementType::Ballots, 1, 1, None),
            board_message(StatementType::Mix, 1, 1, None),
            board_message(StatementType::Mix, 1, 2, None),
            board_message(StatementType::Mix, 2, 1, None),
            board_message(StatementType::Mix, 3, 1, None),
            board_message(StatementType::DecryptionFactors, 3, 1, None),
            board_message(StatementType::DecryptionFactors, 3, 2, None),
            board_message(StatementType::Mix, 4, 1, None),
            board_message(StatementType::DecryptionFactors, 4, 1, None),
            board_message(StatementType::Plaintexts, 4, 1, None),
            board_message(StatementType::Plaintexts, 4, 2, None),
            board_message(StatementType::Mix, 10, 1, None),
            board_message(StatementType::DecryptionFactors, 10, 1, None),
            board_message(StatementType::Plaintexts, 10, 1, None),
            board_message(StatementType::Plaintexts, 11, 1, None),
            board_message(StatementType::Plaintexts, 12, 1, None),
            // a batch no session contest names
            board_message(StatementType::Mix, 99, 1, None),
        ];
        let plaintexts: Vec<&Message> = messages
            .iter()
            .filter(|message| message.statement.get_kind() == StatementType::Plaintexts)
            .collect();
        for agreed in [plaintexts.clone(), plaintexts[..2].to_vec(), vec![]] {
            let expected = progress_with_lists(&tally_session, &contests, &messages, &agreed);
            let actual =
                generate_tally_progress(&tally_session, &contests, &messages, &agreed).unwrap();
            assert_eq!(as_json(&actual), as_json(&expected));
        }
    }

    /// The election's batch list used to be copied and re-sorted for every
    /// contest area, and every count searched lists linearly: quadratic in
    /// the number of areas of an election.
    #[test]
    fn progress_scales_linearly_in_the_areas() {
        let areas = 100_000;
        let tally_session = session(&["e1"]);
        let contests: Vec<TallySessionContest> = (0..areas)
            .map(|area| session_contest("e1", area as i32))
            .collect();
        let messages: Vec<Message> = (0..areas)
            .flat_map(|area| {
                [
                    board_message(StatementType::Mix, area, 1, None),
                    board_message(StatementType::DecryptionFactors, area, 1, None),
                    board_message(StatementType::Plaintexts, area, 1, None),
                ]
            })
            .collect();
        let agreed: Vec<&Message> = messages
            .iter()
            .filter(|message| {
                message.statement.get_kind() == StatementType::Plaintexts
                    && message.statement.get_batch_number() % 2 == 0
            })
            .collect();

        let start = std::time::Instant::now();
        let progress =
            generate_tally_progress(&tally_session, &contests, &messages, &agreed).unwrap();
        let elapsed = start.elapsed();
        eprintln!("progress of {areas} areas in {elapsed:?}");
        assert_eq!(progress.len(), 1);
        assert!((progress[0].progress - 70.0).abs() < 1e-9);
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }
}
