// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use b3::messages::message::Message;
use sequent_core::services::date::ISO8601;
use sequent_core::types::ceremonies::Log;
use std::collections::{BTreeMap, HashSet};
use tracing::{event, instrument, Level};

pub fn message_to_log(message: &Message) -> Log {
    let batch_number = message.statement.get_batch_number();
    let timestamp = message.statement.get_timestamp() * 1000;
    let datetime = ISO8601::timestamp_ms_utc_to_date(timestamp as i64);

    Log {
        created_date: ISO8601::to_string(&datetime),
        log_text: format!(
            "{}: Added message {} for batch {}",
            &message.sender.name,
            message.statement.get_kind().to_string(),
            batch_number
        ),
    }
}

/// Logs how many messages of each kind the board holds. A large board holds
/// millions, so each message is logged only at DEBUG, and only built when
/// that level is on.
#[instrument(skip(messages), err)]
pub fn print_messages(messages: &Vec<Message>, board_name: &str) -> Result<()> {
    event!(Level::INFO, "{}", messages_summary(messages, board_name));

    if tracing::enabled!(Level::DEBUG) {
        let logs = messages
            .iter()
            .map(|message| message_to_log(message))
            .collect();
        for log in sort_logs(&logs).iter() {
            event!(Level::DEBUG, "{}: {}", log.created_date, log.log_text);
        }
    }

    Ok(())
}

/// One line with the number of messages of each kind, in kind order.
pub fn messages_summary(messages: &[Message], board_name: &str) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for message in messages {
        *counts
            .entry(message.statement.get_kind().to_string())
            .or_default() += 1;
    }
    let counts = counts
        .iter()
        .map(|(kind, count)| format!("{kind}={count}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "board {} has {} messages: {}",
        board_name,
        messages.len(),
        counts
    )
}

/// The logs of the messages of the given batches posted at or after
/// `next_timestamp`, oldest first.
#[instrument(skip(messages, batch_ids), err)]
pub fn generate_logs(
    messages: &Vec<Message>,
    next_timestamp: u64,
    batch_ids: &HashSet<i64>,
) -> Result<Vec<Log>> {
    let relevant_messages: Vec<&Message> = messages
        .iter()
        .filter(|message| {
            message.statement.get_timestamp() >= next_timestamp
                && batch_ids.contains(&(message.statement.get_batch_number() as i64))
        })
        .collect();
    let logs = relevant_messages
        .iter()
        .map(|message| message_to_log(message))
        .collect();
    Ok(sort_logs(&logs))
}

#[instrument(skip_all)]
pub fn generate_tally_initial_log(election_ids: &Vec<String>) -> Vec<Log> {
    vec![Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!(
            "Created Tally Ceremony for election ids: {:?}",
            election_ids,
        ),
    }]
}

#[instrument(skip_all)]
pub fn sort_logs(logs: &Vec<Log>) -> Vec<Log> {
    let mut sorted = logs.clone();

    sorted.sort_by(|a, b| {
        let a_date = ISO8601::to_date(&a.created_date).unwrap_or(ISO8601::now());
        let b_date = ISO8601::to_date(&b.created_date).unwrap_or(ISO8601::now());
        a_date.cmp(&b_date)
    });

    sorted
}

#[instrument(skip_all)]
pub fn generate_keys_initial_log(trustee_names: &Vec<String>) -> Vec<Log> {
    vec![Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Created Keys Ceremony with trustees: {:?}", trustee_names,),
    }]
}

#[instrument(skip(current_logs))]
pub fn append_tally_trustee_log(current_logs: &Vec<Log>, trustee_name: &str) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Restored private key for trustee {}", trustee_name,),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_keys_trustee_download_log(current_logs: &Vec<Log>, trustee_name: &str) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Downloaded private key for trustee {}", trustee_name,),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_keys_trustee_check_log(current_logs: &Vec<Log>, trustee_name: &str) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Checked private key for trustee {}", trustee_name,),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_tally_finished(current_logs: &Vec<Log>, election_ids: &Vec<String>) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Finished Tally Ceremony for election ids: {election_ids:?}"),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_tally_updated(current_logs: &Vec<Log>, election_ids: &Vec<String>) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Updated Tally Ceremony for election ids: {election_ids:?}"),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_tally_resumed_after_resolution(current_logs: &Vec<Log>) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: "Tally execution resumed after tie-break resolution submission".to_string(),
    });
    sort_logs(&logs)
}

#[instrument(skip(current_logs))]
pub fn append_tally_recount_log(current_logs: &Vec<Log>, election_ids: &Vec<String>) -> Vec<Log> {
    let mut logs: Vec<Log> = current_logs.clone();
    logs.push(Log {
        created_date: ISO8601::to_string(&ISO8601::now()),
        log_text: format!("Recount launched for election ids: {election_ids:?}"),
    });
    sort_logs(&logs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::weight_batches::test_messages::board_message;
    use b3::messages::statement::StatementType;

    /// `generate_logs` as it was, with a list of batches.
    fn logs_with_list(
        messages: &Vec<Message>,
        next_timestamp: u64,
        batch_ids: &Vec<i64>,
    ) -> Vec<Log> {
        let logs = messages
            .iter()
            .filter(|message| {
                message.statement.get_timestamp() >= next_timestamp
                    && batch_ids.contains(&(message.statement.get_batch_number() as i64))
            })
            .map(message_to_log)
            .collect();
        sort_logs(&logs)
    }

    fn texts(logs: &[Log]) -> Vec<(String, String)> {
        logs.iter()
            .map(|log| (log.created_date.clone(), log.log_text.clone()))
            .collect()
    }

    #[test]
    fn logs_match_the_list_implementation() {
        let messages: Vec<Message> = (0..40)
            .map(|index| {
                let kind = [
                    StatementType::Ballots,
                    StatementType::Mix,
                    StatementType::DecryptionFactors,
                    StatementType::Plaintexts,
                ][index % 4]
                    .clone();
                board_message(
                    kind,
                    index % 7,
                    1_700_000_000 + (index as u64 * 37) % 11,
                    None,
                )
            })
            .collect();
        for batches in [vec![], vec![0], vec![1, 3, 3, 5], vec![6, 99, 2]] {
            let set: HashSet<i64> = batches.iter().copied().collect();
            for next_timestamp in [0, 1_700_000_004, 1_800_000_000] {
                assert_eq!(
                    texts(&generate_logs(&messages, next_timestamp, &set).unwrap()),
                    texts(&logs_with_list(&messages, next_timestamp, &batches)),
                    "batches {batches:?}, from {next_timestamp}"
                );
            }
        }
    }

    #[test]
    fn the_summary_counts_messages_by_kind() {
        let messages = vec![
            board_message(StatementType::Mix, 1, 1, None),
            board_message(StatementType::Ballots, 1, 1, None),
            board_message(StatementType::Mix, 2, 1, None),
        ];
        assert_eq!(
            messages_summary(&messages, "board"),
            format!(
                "board board has 3 messages: {}=1, {}=2",
                StatementType::Ballots,
                StatementType::Mix
            )
        );
    }
}
