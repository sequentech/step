// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Where the time of reading and verifying a board goes, per message. Not a
//! check: run it by hand to measure, in the profile you want to measure,
//! `cargo test -p b3 board_read_cost -- --ignored --nocapture`.

use super::synthetic::*;
use super::*;
use std::time::{Duration, Instant};
use strand::serialization::{StrandDeserialize, StrandSerialize};

fn per_message(total: Duration, count: usize) -> String {
    format!("{:>9.1} µs", total.as_secs_f64() * 1e6 / count as f64)
}

fn time<T>(label: &str, count: usize, mut work: impl FnMut() -> T) -> Duration {
    let start = Instant::now();
    std::hint::black_box(work());
    let elapsed = start.elapsed();
    println!("{label:<52} {}", per_message(elapsed, count));
    elapsed
}

fn measure(batches: usize, sizes: ArtifactSizes, label: &str) {
    let board = synthetic_board(batches, sizes);
    let rows = serialized(&board.messages);
    let n = rows.len();
    let bytes: usize = rows.iter().map(Vec::len).sum();
    println!(
        "\n== {label}: {n} messages, {} bytes per row on average",
        bytes / n
    );
    println!(
        "size_of Message {} B, Statement {} B, Sender {} B",
        std::mem::size_of::<Message>(),
        std::mem::size_of::<Statement>(),
        std::mem::size_of::<crate::messages::message::Sender>()
    );
    let cfg = &board.cfg;

    let messages: Vec<Message> = rows
        .iter()
        .map(|row| Message::strand_deserialize(row).unwrap())
        .collect();
    println!("-- one thread, per message:");
    time("deserialize the row (whole message)", n, || {
        rows.iter()
            .map(|row| Message::strand_deserialize(row).unwrap())
            .count()
    });
    time(
        "  of which: decode the sender key (point decompression)",
        n,
        || {
            messages
                .iter()
                .map(|m| {
                    StrandSignaturePk::from_bytes(
                        m.sender.pk.strand_serialize().unwrap()[..]
                            .try_into()
                            .unwrap(),
                    )
                    .unwrap()
                })
                .count()
        },
    );
    time("serialize the statement (signed bytes)", n, || {
        messages
            .iter()
            .map(|m| m.statement.strand_serialize().unwrap())
            .count()
    });
    let statements: Vec<Vec<u8>> = messages
        .iter()
        .map(|m| m.statement.strand_serialize().unwrap())
        .collect();
    time("check the signature (ed25519)", n, || {
        messages
            .iter()
            .zip(&statements)
            .map(|(m, bytes)| m.sender.pk.verify(&m.signature, bytes).unwrap())
            .count()
    });
    time(
        "serialize + hash the configuration (each message)",
        n,
        || {
            messages
                .iter()
                .map(|_| strand::hash::hash(&cfg.strand_serialize().unwrap()).unwrap())
                .count()
        },
    );
    time("hash the artifact", n, || {
        messages
            .iter()
            .filter_map(|m| m.artifact.as_ref())
            .map(|a| strand::hash::hash_to_array(a).unwrap())
            .count()
    });
    time("find the sender in the configuration", n, || {
        messages
            .iter()
            .map(|m| cfg.get_trustee_position(&m.sender.pk))
            .count()
    });
    time("clone statement + artifact (VerifiedMessage)", n, || {
        messages
            .iter()
            .map(|m| (m.statement.clone(), m.artifact.clone()))
            .count()
    });
    let whole = time("verify_message (all of the above but decoding)", n, || {
        messages
            .iter()
            .map(|m| verify_message(m, cfg).unwrap())
            .count()
    });
    let config_hash = strand::hash::hash(&cfg.strand_serialize().unwrap()).unwrap();
    time("verify_message_with (configuration hashed once)", n, || {
        messages
            .iter()
            .map(|m| verify_message_with(m, cfg, &config_hash).unwrap())
            .count()
    });

    println!("-- whole board, verify_board_in_pool (decoded beforehand):");
    for threads in [1, 2, 4, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let elapsed = time(&format!("{threads} threads, wall time"), n, || {
            verify_board_in_pool::<strand::backend::ristretto::RistrettoCtx>(
                &messages,
                &cfg.protocol_manager,
                &pool,
            )
            .unwrap()
        });
        println!(
            "{:<52} {:>9.2}x",
            "  speed-up over one thread, verify only",
            whole.as_secs_f64() / elapsed.as_secs_f64()
        );
    }
    let held = |m: &Message| {
        std::mem::size_of::<Message>()
            + m.sender.name.capacity()
            + m.artifact.as_ref().map_or(0, Vec::capacity)
    };
    let whole_board: usize = messages.iter().map(held).sum();
    let read = {
        let mut reader = BoardReader::<strand::backend::ristretto::RistrettoCtx, _>::new(
            cfg.protocol_manager.clone(),
            |m: &Message| {
                matches!(
                    m.statement,
                    Statement::Configuration(..)
                        | Statement::PublicKey(..)
                        | Statement::PublicKeySigned(..)
                        | Statement::Ballots(..)
                        | Statement::Plaintexts(..)
                        | Statement::PlaintextsSigned(..)
                )
            },
        );
        reader.push_page(
            rows.iter().map(|r| r.as_slice()).collect(),
            &rayon::ThreadPoolBuilder::new().build().unwrap(),
        );
        reader.finish().unwrap()
    };
    let kept: usize = read.retained.iter().map(held).sum::<usize>()
        + read
            .summaries
            .iter()
            .map(|s| std::mem::size_of::<MessageSummary>() + s.sender_name.capacity())
            .sum::<usize>();
    println!(
        "held after the read: whole board {:.1} MiB ({} B/message); kept by a tally {:.1} MiB ({} B/message); raw rows {:.1} MiB",
        whole_board as f64 / 1048576.0,
        whole_board / n,
        kept as f64 / 1048576.0,
        kept / n,
        bytes as f64 / 1048576.0
    );
    println!("-- whole board, read_board (decode + verify + summarize, by page):");
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        time(&format!("{threads} threads, wall time"), n, || {
            let mut reader = BoardReader::<strand::backend::ristretto::RistrettoCtx, _>::new(
                cfg.protocol_manager.clone(),
                |_| true,
            );
            for page in rows.chunks(2_500) {
                reader.push_page(page.iter().map(|r| r.as_slice()).collect::<Vec<_>>(), &pool);
            }
            reader.finish().unwrap()
        });
    }
}

#[test]
#[ignore]
fn board_read_cost() {
    measure(
        4_000,
        ArtifactSizes::EMPTY_BATCHES,
        "batches with few ballots",
    );
    measure(
        400,
        ArtifactSizes::HUNDRED_BALLOTS,
        "batches of a hundred ballots",
    );
}
