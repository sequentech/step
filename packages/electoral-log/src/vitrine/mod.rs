// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Step's side of Vitrine, the transparency logs: the entries step submits, the
//! statements it signs and the receipt chains it stores. Step depends on no
//! Vitrine crate: it encodes these objects itself, and the tests check them
//! against Vitrine's vectors (`tests/vitrine-vectors/`).

pub mod entry;
pub mod head;
pub mod mldsa;
pub mod note;
pub mod proof;
pub mod statement;

pub use entry::{
    is_election_tag, leaf_hash, ElectionEntry, EventKind, EventsEntry, Field, Hash, HeadZero,
    ReceivedProof, Stage, Subject, ELECTION_MEANING_HASH, ELECTION_TAG, EVENTS_MEANING_HASH,
    EVENTS_TAG, MAX_ENTRY_SIZE,
};
pub use head::{
    checkpoint_body, cosignature_message, head_accepted_at, head_is_fresh, parse_head0,
    HEAD_MAX_AGE, HEAD_SKEW, MAX_HEAD0_BYTES,
};
pub use note::{KeyKind, NoteSigner, Vkey};
pub use proof::{receipt_chain, ChainBlock, Submitted, BLOCK_HEAD0};
pub use statement::{
    election_key_hash, normalize_policy_id, policy_note_id, style_digest, style_list, styles_hash,
    ConfigStatement, Demo, MilestoneKind, MilestoneStatement, Release, Visibility,
};
