// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The platform's side of the bulletin boards of crypto core
//! (`packages/wbraid`: braid, the `cryptography` crate and the b4 board
//! service).
//!
//! braid gives the protocol: a committee of trustees runs a distributed key
//! generation on a board, then mixes and decrypts every tally of that key on
//! child boards.
//! This crate implements what the *platform* decides around it as the boards'
//! protocol manager; how boards are named, how keys and ballots are written
//! down in the database and in a trustee's keys file, which trustees make up a
//! committee or a tally's quorum, and what a ceremony's or a tally session's
//! state becomes when a board says a trustee has published its shares or its
//! plaintexts, or a trustee reports a halt, etc.
//!
//! `board` handles native platform I/O. `trustee_sessions` drives both native
//! and browser runners through transport and persistence interfaces; `browser`
//! binds those sessions to browser fetch and IndexedDB. Other modules are pure.
//!
//! # Uses
//!
//! `windmill` drives the ceremonies with it, harvest answers the trustees with
//! its request and response types, and the trustee program shares the same
//! board names, key encodings and keys file, so nothing about a board is
//! decided twice in two places.

mod ballot;
#[cfg(feature = "native")]
mod board;
#[cfg(feature = "browser")]
mod browser;
mod ceremony;
mod committee;
mod configuration;
mod custody;
mod encoding;
mod ids;
pub mod keyring;
pub mod sealed_keys;
mod secrets;
mod tally;
mod tally_board;
mod tally_view;
mod trustee_api;
pub mod trustee_sessions;
mod trustee_transport;
pub mod verification;
mod view;

#[cfg(test)]
mod tests;

use cryptography::context::{Context, RistrettoCtx};
use cryptography::utils::signatures::SignatureScheme;

/// The cryptographic context the platform runs the protocol in.
pub type Ctx = RistrettoCtx;
pub(crate) type Scheme = <Ctx as Context>::SignatureScheme;
pub(crate) type Rng = <Ctx as Context>::Rng;
pub(crate) type VerifyingKey = <Scheme as SignatureScheme<Rng>>::Verifier;
pub(crate) type Element = <Ctx as Context>::Element;
pub(crate) type Scalar = <Ctx as Context>::Scalar;
pub(crate) type Signer = <Scheme as SignatureScheme<Rng>>::Signer;
/// The platform's own signing identity on a board: braid calls the participant
/// that authors a `Configuration` the protocol manager, and the platform is
/// that participant.
pub type BoardManager = wbraid::protocol_manager::ProtocolManager<Ctx>;
pub use custody::{CustodyProof, CustodyRequest};

pub use ballot::BallotCiphertext;
#[cfg(feature = "native")]
pub use board::{BoardHandle, BoardService};
pub use ceremony::{
    initial_trustees, transition, CeremonyState, PlatformEvent, Timestamps,
};
pub use committee::{Committee, RawTrusteeRecord};
pub use configuration::{DkgBoard, SignedConfiguration};
pub use encoding::{
    encode_manager_key, generate_manager, parse_manager_key, ElementPayload,
    HashHex,
};
pub use ids::BoardName;
pub use keyring::KeyRing;
pub use secrets::{SealableKeys, TrusteePublicKeys, TrusteeSecrets};
pub use sequent_core::types::ceremonies::TrusteeKeysCustody;
pub use sequent_core::types::protocol_board::ProtocolBoardKind;
pub use tally::{
    transition as tally_transition, TallyBoardReading, TallyBoardRef,
    TallyEvent, TallySessionState,
};
pub use tally_board::{Quorum, SignedBallots, TallyBoard};
pub use tally_view::TallyView;
pub use trustee_api::{
    hsm_service_failure, TrusteeAction, TrusteeActionFailure,
    TrusteeActionKind, TrusteeActionOutcome, TrusteeActionResult, TrusteeBoard,
    TrusteeBoardsResponse, TrusteeEventUpdates, TrusteeReport,
    TrusteeReportKind,
};
pub use view::{DkgStatus, DkgView};

#[cfg(feature = "native")]
fn timestamp() -> u64 {
    wbraid::native::timestamp()
}
#[cfg(all(feature = "browser", not(feature = "native")))]
fn timestamp() -> u64 {
    wbraid::wasm::timestamp()
}
