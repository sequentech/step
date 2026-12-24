// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! STEP's keyword libraries, ported from the Python libraries that were under
//! `scripts/e2e/robot`. Each library keeps that name, and the test data imports
//! it by name (`Library    BatteryElection`).

pub mod admin_portal;
pub mod audit_tool;
pub mod ballot_audit;
pub mod ballot_backgrounds;
pub mod ballot_behaviour;
pub mod ballot_builder_refusals;
pub mod ballot_layout;
pub mod ballot_service;
pub mod ballot_stack;
pub mod battery_election;
pub mod benchmark;
pub mod benchmark_case;
pub mod benchmark_storage;
pub mod browser;
pub mod cast_load;
pub mod election_rules;
pub mod election_stack;
pub mod enum_schema;
pub mod event_branding;
pub mod event_contracts;
pub mod evidence;
#[cfg(test)]
pub mod fake_page;
pub mod fixtures;
pub mod instructions;
pub mod journeys;
pub mod lane_guard;
#[cfg(test)]
mod live_pages;
pub mod observations;
pub mod pg_wire;
pub mod plurality_election;
#[cfg(test)]
mod portal_offline_tests;
pub mod portal_voter;
pub mod process;
pub mod product;
pub mod py;
pub mod python_random;
pub mod random_election;
pub mod review_rules;
pub mod scratch;
pub mod settings;
pub mod shared_events;
pub mod tally_stack;
pub mod telephone_voting;
pub mod velvet_count;
pub mod voter_options;

use crate::library::LibraryDef;

/// Every native STEP library.
pub fn all() -> Vec<LibraryDef> {
    vec![
        admin_portal::library(),
        ballot_audit::library(),
        ballot_backgrounds::library(),
        ballot_behaviour::library(),
        ballot_layout::library(),
        ballot_service::library(),
        ballot_stack::library(),
        battery_election::library(),
        ballot_builder_refusals::library(),
        election_rules::library(),
        election_stack::library(),
        event_branding::library(),
        event_contracts::library(),
        instructions::library(),
        portal_voter::library(),
        review_rules::library(),
        tally_stack::library(),
        telephone_voting::library(),
        plurality_election::library(),
        velvet_count::library(),
        voter_options::library(),
        random_election::library(),
        random_election::stack::library(),
        enum_schema::library(),
    ]
}
