// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/// Interactive simulation of the protocol.
pub mod dbg;
/// Test the shares included in the public key.
#[cfg(test)]
mod dkg_shares_test;
/// Test the protocol using a grpc board.
pub mod protocol_test_grpc;
/// Test the protocol using an in memory board.
pub mod protocol_test_memory;
/// Test plaintext signing against the decryption factors it references.
#[cfg(test)]
mod sign_plaintexts_test;
/// An in-memory board.
pub mod vector_board;
/// An in-memory session (for one trustee).
pub mod vector_session;
