// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `BoardReader` against the reference it replaces: deserialize every row,
//! then `verify_board` the whole board. Same result on valid boards, same
//! error on faulty ones, wherever the fault sits relative to page boundaries.

use super::synthetic::*;
use super::*;
use crate::messages::message::Signer;
use strand::{
    backend::ristretto::RistrettoCtx,
    serialization::StrandSerialize,
    signature::{StrandSignaturePk, StrandSignatureSk},
};

const PAGE_SIZES: [usize; 5] = [1, 16, 50, 281, 1_000];

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

/// What the tally kept before: every row deserialized, then the whole board
/// verified.
fn reference(rows: &[Vec<u8>], manager: &StrandSignaturePk) -> Result<(Vec<u8>, Vec<Message>)> {
    let messages = rows
        .iter()
        .map(|row| Message::strand_deserialize(row))
        .collect::<Result<Vec<_>, _>>()?;
    let config = verify_board::<RistrettoCtx>(&messages, manager)?;
    Ok((config.strand_serialize()?, messages))
}

fn keep_results(message: &Message) -> bool {
    matches!(
        message.statement.get_kind(),
        StatementType::Ballots | StatementType::Plaintexts | StatementType::PlaintextsSigned
    )
}

fn read(
    rows: &[Vec<u8>],
    manager: &StrandSignaturePk,
    page_size: usize,
    pool: &rayon::ThreadPool,
) -> Result<ReadBoard<RistrettoCtx>> {
    let mut reader = BoardReader::<RistrettoCtx, _>::new(manager.clone(), keep_results);
    for page in rows.chunks(page_size) {
        reader.push_page(page.iter().map(Vec::as_slice).collect(), pool);
    }
    reader.finish()
}

/// The reader gives the reference's outcome for every page size: on success
/// the same configuration, a summary of every message and exactly the
/// retained ones; on failure the same error.
fn assert_same_outcome(rows: &[Vec<u8>], manager: &StrandSignaturePk) -> Result<(), String> {
    let expected = reference(rows, manager);
    let pools = [pool(1), pool(8)];
    for page_size in PAGE_SIZES {
        for pool in &pools {
            let actual = read(rows, manager, page_size, pool);
            match (&expected, actual) {
                (Ok((config, messages)), Ok(board)) => {
                    assert_eq!(&board.configuration.strand_serialize().unwrap(), config);
                    let summaries: Vec<MessageSummary> =
                        messages.iter().map(MessageSummary::from).collect();
                    assert_eq!(board.summaries, summaries, "page size {page_size}");
                    let retained: Vec<Vec<u8>> = messages
                        .iter()
                        .filter(|m| keep_results(m))
                        .map(|m| m.strand_serialize().unwrap())
                        .collect();
                    assert_eq!(serialized(&board.retained), retained);
                }
                (Err(expected), Err(actual)) => {
                    assert_eq!(
                        actual.to_string(),
                        expected.to_string(),
                        "page size {page_size}"
                    );
                }
                (Ok(_), Err(actual)) => panic!("page size {page_size}: rejected: {actual}"),
                (Err(expected), Ok(_)) => {
                    panic!("page size {page_size}: accepted, reference says {expected}")
                }
            }
        }
    }
    expected.map(|_| ()).map_err(|error| error.to_string())
}

fn board() -> (SyntheticBoard, Vec<Vec<u8>>) {
    let board = synthetic_board(30, ArtifactSizes::EMPTY_BATCHES);
    let rows = serialized(&board.messages);
    (board, rows)
}

/// Positions around the page boundaries of every page size, the ends and the
/// configuration message.
fn positions(len: usize) -> Vec<usize> {
    let mut positions = vec![0, 1, 2, len / 2, len - 2, len - 1];
    for page_size in PAGE_SIZES {
        for boundary in (page_size..len).step_by(page_size).take(3) {
            positions.extend([boundary - 1, boundary, boundary + 1]);
        }
    }
    positions.retain(|position| *position < len);
    positions.sort();
    positions.dedup();
    positions
}

fn row(message: &Message) -> Vec<u8> {
    message.strand_serialize().unwrap()
}

#[test]
fn a_valid_board_reads_as_the_reference_reads_it() {
    let (board, rows) = board();
    assert_eq!(rows.len(), 13 + 30 * 9);
    assert_same_outcome(&rows, &board.cfg.protocol_manager).unwrap();
}

#[test]
fn an_empty_board_misses_its_configuration() {
    let (board, _) = board();
    assert_eq!(
        assert_same_outcome(&[], &board.cfg.protocol_manager),
        Err("Board configuration is missing".to_string())
    );
}

#[test]
fn a_board_under_another_manager_is_foreign() {
    let (_, rows) = board();
    let other = StrandSignaturePk::from_sk(&StrandSignatureSk::gen().unwrap()).unwrap();
    assert_eq!(
        assert_same_outcome(&rows, &other),
        Err("Board configuration does not match the trusted manager".to_string())
    );
}

#[test]
fn a_tampered_artifact_is_rejected_wherever_it_is() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        let mut message = Message::strand_deserialize(&rows[position]).unwrap();
        let Some(artifact) = message.artifact.as_mut() else {
            continue;
        };
        artifact.push(1);
        let mut tampered = rows.clone();
        tampered[position] = row(&message);
        assert!(
            assert_same_outcome(&tampered, &board.cfg.protocol_manager).is_err(),
            "position {position}"
        );
    }
}

#[test]
fn a_tampered_statement_fails_its_signature_wherever_it_is() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        let mut message = Message::strand_deserialize(&rows[position]).unwrap();
        message.statement = match message.statement {
            Statement::MixSigned(ts, c, b, m, s, h) => Statement::MixSigned(ts + 1, c, b, m, s, h),
            Statement::Plaintexts(ts, c, b, p, d, h, k) => {
                Statement::Plaintexts(ts + 1, c, b, p, d, h, k)
            }
            Statement::Ballots(ts, c, b, h, k, t) => Statement::Ballots(ts, c, b + 1, h, k, t),
            _ => continue,
        };
        let mut tampered = rows.clone();
        tampered[position] = row(&message);
        let error = assert_same_outcome(&tampered, &board.cfg.protocol_manager).unwrap_err();
        assert!(
            error.starts_with("Signature verification failed"),
            "{error}"
        );
    }
}

#[test]
fn a_wrong_signer_is_rejected_wherever_it_is() {
    let (board, rows) = board();
    let outsider = Manager::new(StrandSignatureSk::gen().unwrap());
    for position in positions(rows.len()) {
        let message = Message::strand_deserialize(&rows[position]).unwrap();
        if matches!(message.statement, Statement::Configuration(..)) {
            continue;
        }
        // Another configured trustee's key on the message, a valid signature
        // by an outsider, and a trustee statement validly signed by the
        // manager, who may not make it.
        let mut other_trustee = message.try_clone().unwrap();
        other_trustee.sender.pk = board.cfg.trustees[2].clone();
        let by_outsider = outsider
            .sign(message.statement.clone(), message.artifact.clone())
            .unwrap();
        let by_manager = board
            .manager
            .sign(message.statement.clone(), message.artifact.clone())
            .unwrap();
        for forged in [other_trustee, by_outsider, by_manager] {
            let mut tampered = rows.clone();
            tampered[position] = row(&forged);
            let outcome = assert_same_outcome(&tampered, &board.cfg.protocol_manager);
            // The manager may sign ballots, so only that forgery stands.
            if !(matches!(message.statement, Statement::Ballots(..))
                && forged.sender.pk == board.cfg.protocol_manager)
            {
                assert!(outcome.is_err(), "position {position}");
            }
        }
    }
}

#[test]
fn an_undecodable_row_is_reported_before_any_other_fault() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        let mut broken = rows.clone();
        broken[position] = vec![1, 2, 3];
        // An earlier signature fault and a later one do not change the error.
        let mut message = Message::strand_deserialize(&rows[rows.len() / 3]).unwrap();
        message.signature = Message::strand_deserialize(&rows[rows.len() / 3 + 1])
            .unwrap()
            .signature;
        if position != rows.len() / 3 {
            broken[rows.len() / 3] = row(&message);
        }
        assert!(assert_same_outcome(&broken, &board.cfg.protocol_manager).is_err());
    }
}

#[test]
fn a_second_configuration_is_foreign_wherever_it_is() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        let mut doubled = rows.clone();
        doubled.insert(position, rows[0].clone());
        assert_eq!(
            assert_same_outcome(&doubled, &board.cfg.protocol_manager),
            Err("Board configuration does not match the trusted manager".to_string()),
            "position {position}"
        );
        // Also when an earlier message is faulty.
        let mut message = Message::strand_deserialize(&doubled[5]).unwrap();
        message.sender.pk = board.cfg.trustees[2].clone();
        doubled[5] = row(&message);
        assert_eq!(
            assert_same_outcome(&doubled, &board.cfg.protocol_manager),
            Err("Board configuration does not match the trusted manager".to_string()),
        );
    }
}

#[test]
fn a_configuration_after_other_messages_verifies_them_as_before() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        let mut moved = rows.clone();
        let config = moved.remove(0);
        moved.insert(position, config);
        assert_same_outcome(&moved, &board.cfg.protocol_manager).unwrap();
        // A fault before the late configuration is still found.
        let mut message =
            Message::strand_deserialize(&moved[if position == 0 { 1 } else { 0 }]).unwrap();
        message.sender.pk = board.cfg.trustees[2].clone();
        moved[if position == 0 { 1 } else { 0 }] = row(&message);
        assert!(assert_same_outcome(&moved, &board.cfg.protocol_manager).is_err());
    }
}

#[test]
fn duplicated_and_reordered_messages_are_judged_as_before() {
    let (board, rows) = board();
    for position in positions(rows.len()) {
        // Verification checks each message on its own: a repeated or
        // reordered message is accepted, as it was.
        let mut duplicated = rows.clone();
        duplicated.insert(
            position,
            rows[rows.len() - 1 - position.min(rows.len() - 2)].clone(),
        );
        assert_same_outcome(&duplicated, &board.cfg.protocol_manager).unwrap();
    }
    let mut reversed = rows.clone();
    reversed[1..].reverse();
    assert_same_outcome(&reversed, &board.cfg.protocol_manager).unwrap();
}

#[test]
fn of_several_faults_the_first_in_board_order_is_reported() {
    let (board, rows) = board();
    let positions = positions(rows.len());
    for first in positions.iter().copied().filter(|p| *p > 0) {
        for second in positions.iter().copied().filter(|p| *p > first) {
            let mut faulty = rows.clone();
            let mut a = Message::strand_deserialize(&rows[first]).unwrap();
            a.sender.pk = board.cfg.trustees[2].clone();
            faulty[first] = row(&a);
            let mut b = Message::strand_deserialize(&rows[second]).unwrap();
            b.artifact = Some(vec![9]);
            faulty[second] = row(&b);
            assert!(assert_same_outcome(&faulty, &board.cfg.protocol_manager).is_err());
        }
    }
}
