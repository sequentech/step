// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! STEP's keyword libraries, ported from the Python libraries under
//! `scripts/e2e/robot`. Each module keeps the Python library's name so the
//! `Library` imports in the test data need no change.

pub mod audit_tool;
pub mod ballot_audit;
pub mod ballot_backgrounds;
pub mod ballot_builder_refusals;
pub mod ballot_service;
pub mod ballot_stack;
pub mod battery_election;
pub mod election_rules;
pub mod election_stack;
pub mod event_contracts;
pub mod evidence;
pub mod fixtures;
pub mod journeys;
pub mod lane_guard;
pub mod plurality_election;
pub mod process;
pub mod product;
pub mod py;
pub mod python_random;
pub mod review_rules;
pub mod scratch;
pub mod settings;
pub mod tally_stack;
pub mod telephone_voting;
pub mod velvet_count;

use crate::library::LibraryDef;

/// Every native STEP library.
pub fn all() -> Vec<LibraryDef> {
    vec![
        ballot_audit::library(),
        ballot_backgrounds::library(),
        ballot_service::library(),
        ballot_stack::library(),
        battery_election::library(),
        ballot_builder_refusals::library(),
        election_rules::library(),
        election_stack::library(),
        event_contracts::library(),
        review_rules::library(),
        tally_stack::library(),
        telephone_voting::library(),
        plurality_election::library(),
        velvet_count::library(),
    ]
}
