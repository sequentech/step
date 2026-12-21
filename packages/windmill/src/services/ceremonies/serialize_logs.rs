// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use b3::messages::trusted_board::BoardEntry;
use sequent_core::services::date::ISO8601;
use sequent_core::types::ceremonies::Log;
use std::collections::{BTreeMap, HashSet};
use tracing::{event, instrument, Level};

/// Up to this many board messages, a tally's log has one entry per message.
/// The log is saved whole with every execution and Postgres rejects a JSON
/// array over 256 MB, so a larger board is logged as totals.
pub const MAX_DETAILED_BOARD_LOGS: usize = 1_000;

pub fn message_to_log<M: BoardEntry>(message: &M) -> Log {
    let batch_number = message.batch();
    let timestamp = message.timestamp() * 1000;
    let datetime = ISO8601::timestamp_ms_utc_to_date(timestamp as i64);

    Log {
        created_date: ISO8601::to_string(&datetime),
        log_text: format!(
            "{}: Added message {} for batch {}",
            message.sender_name(),
            message.kind().to_string(),
            batch_number
        ),
    }
}

/// Logs how many messages of each kind the board holds. A large board holds
/// millions, so each message is logged only at DEBUG, and only built when
/// that level is on.
#[instrument(skip(messages), err)]
pub fn print_messages<M: BoardEntry>(messages: &[M], board_name: &str) -> Result<()> {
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
pub fn messages_summary<M: BoardEntry>(messages: &[M], board_name: &str) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for message in messages {
        *counts.entry(message.kind().to_string()).or_default() += 1;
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
pub fn generate_logs<M: BoardEntry>(
    messages: &[M],
    next_timestamp: u64,
    batch_ids: &HashSet<i64>,
) -> Result<Vec<Log>> {
    let relevant_messages: Vec<&M> = messages
        .iter()
        .filter(|message| {
            message.timestamp() >= next_timestamp && batch_ids.contains(&(message.batch() as i64))
        })
        .collect();
    let logs = relevant_messages
        .iter()
        .map(|message| message_to_log(*message))
        .collect();
    Ok(sort_logs(&logs))
}

/// The log of a tally ceremony after a run. While the session has up to
/// `MAX_DETAILED_BOARD_LOGS` messages on the board, the ones posted at or
/// after `next_timestamp` are added one by one. Past that, the totals of the
/// whole session replace the message entries of this and earlier runs.
#[instrument(skip_all, err)]
pub fn update_tally_board_logs<M: BoardEntry>(
    current_logs: &[Log],
    messages: &[M],
    session_start: u64,
    next_timestamp: u64,
    batch_ids: &HashSet<i64>,
) -> Result<Vec<Log>> {
    let session_messages = || {
        messages.iter().filter(|message| {
            message.timestamp() >= session_start && batch_ids.contains(&(message.batch() as i64))
        })
    };

    let mut logs: Vec<Log>;
    if session_messages().count() <= MAX_DETAILED_BOARD_LOGS {
        logs = current_logs.to_vec();
        logs.extend(generate_logs(messages, next_timestamp, batch_ids)?);
    } else {
        logs = current_logs
            .iter()
            .filter(|log| !is_board_log(log))
            .cloned()
            .collect();
        logs.extend(board_total_logs(session_messages()));
    }
    Ok(sort_logs(&logs))
}

/// One entry per sender and message kind, dated at its last message.
fn board_total_logs<'a, M: BoardEntry + 'a>(messages: impl Iterator<Item = &'a M>) -> Vec<Log> {
    let mut totals: BTreeMap<(&str, String), (usize, u64)> = BTreeMap::new();
    for message in messages {
        let (count, last) = totals
            .entry((message.sender_name(), message.kind().to_string()))
            .or_default();
        *count += 1;
        *last = (*last).max(message.timestamp());
    }
    totals
        .into_iter()
        .map(|((sender, kind), (count, last))| Log {
            created_date: ISO8601::to_string(&ISO8601::timestamp_ms_utc_to_date(
                last as i64 * 1000,
            )),
            log_text: format!("{sender}: Added {count} messages {kind}"),
        })
        .collect()
}

/// Whether an entry was written by `message_to_log` or `board_total_logs`.
fn is_board_log(log: &Log) -> bool {
    let Some((_, added)) = log.log_text.split_once(": Added ") else {
        return false;
    };
    added.starts_with("message ")
        || added.split_once(" messages ").is_some_and(|(count, _)| {
            !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit())
        })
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
    use b3::messages::{message::Message, statement::StatementType};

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

    const SESSION_START: u64 = 1_700_000_000;

    fn log(seconds: u64, text: &str) -> Log {
        Log {
            created_date: ISO8601::to_string(&ISO8601::timestamp_ms_utc_to_date(
                seconds as i64 * 1000,
            )),
            log_text: text.to_string(),
        }
    }

    /// One mix and one plaintexts message per batch, a second apart.
    fn board(batches: usize) -> Vec<Message> {
        (0..batches)
            .flat_map(|batch| {
                let timestamp = SESSION_START + 10 + batch as u64;
                [StatementType::Mix, StatementType::Plaintexts]
                    .map(|kind| board_message(kind, batch, timestamp, None))
            })
            .collect()
    }

    fn all_batches(batches: usize) -> HashSet<i64> {
        (0..batches as i64).collect()
    }

    fn total_logs(messages: &[Message], batches: usize) -> Vec<(String, String)> {
        let sender = messages[0].sender_name();
        let last = SESSION_START + 10 + batches as u64 - 1;
        texts(&[
            log(
                last,
                &format!("{sender}: Added {batches} messages {}", StatementType::Mix),
            ),
            log(
                last,
                &format!(
                    "{sender}: Added {batches} messages {}",
                    StatementType::Plaintexts
                ),
            ),
        ])
    }

    #[test]
    fn a_small_board_keeps_one_log_per_message() {
        let batches = MAX_DETAILED_BOARD_LOGS / 2;
        let messages = board(batches);
        let ids = all_batches(batches);
        let created = log(SESSION_START, "Created");
        let next_timestamp = SESSION_START + 20;

        let logs = update_tally_board_logs(
            &[created.clone()],
            &messages,
            SESSION_START,
            next_timestamp,
            &ids,
        )
        .unwrap();

        let mut expected = vec![created];
        expected.extend(generate_logs(&messages, next_timestamp, &ids).unwrap());
        assert_eq!(texts(&logs), texts(&expected));
    }

    #[test]
    fn a_large_board_is_logged_as_totals() {
        let batches = MAX_DETAILED_BOARD_LOGS / 2 + 1;
        let messages = board(batches);
        let created = log(SESSION_START, "Created");

        let logs = update_tally_board_logs(
            &[created.clone()],
            &messages,
            SESSION_START,
            SESSION_START,
            &all_batches(batches),
        )
        .unwrap();

        let mut expected = texts(&[created]);
        expected.extend(total_logs(&messages, batches));
        assert_eq!(texts(&logs), expected);
    }

    #[test]
    fn totals_replace_the_board_logs_of_earlier_runs() {
        let batches = MAX_DETAILED_BOARD_LOGS;
        let messages = board(batches);
        let ids = all_batches(batches);
        let created = log(SESSION_START, "Created");
        let updated = log(SESSION_START + 5, "Updated");
        let mut logs = vec![created.clone(), updated.clone()];
        logs.extend(generate_logs(&messages[..40], SESSION_START, &ids).unwrap());

        // The later runs start at a message already counted.
        for seen in [batches + 10, batches * 2, batches * 2] {
            logs = update_tally_board_logs(
                &logs,
                &messages[..seen],
                SESSION_START,
                messages[seen - 1].timestamp(),
                &ids,
            )
            .unwrap();
        }

        let mut expected = texts(&[created, updated]);
        expected.extend(total_logs(&messages, batches));
        assert_eq!(texts(&logs), expected);
    }

    #[test]
    fn totals_leave_out_other_batches_and_earlier_messages() {
        let batches = MAX_DETAILED_BOARD_LOGS;
        let mut messages = board(batches);
        let expected = total_logs(&messages, batches);
        messages.push(board_message(
            StatementType::Mix,
            batches + 1,
            SESSION_START + 20,
            None,
        ));
        messages.push(board_message(
            StatementType::Mix,
            0,
            SESSION_START - 1,
            None,
        ));

        let logs = update_tally_board_logs(
            &[],
            &messages,
            SESSION_START,
            SESSION_START,
            &all_batches(batches),
        )
        .unwrap();

        assert_eq!(texts(&logs), expected);
    }
}
