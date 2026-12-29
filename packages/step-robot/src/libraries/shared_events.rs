// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Run-wide events shared by browser cases: one import, key ceremony and
//! publication each. Ported from `scripts/e2e/robot/battery/portal/shared_events.py`.
//!
//! [`building`] is the event being authored while its Robot keyword runs;
//! fixture keywords write to it instead of the case's own event ([`with_target`]).
//! The ready events are kept by name and the reason an event could not be
//! prepared is remembered, so every case that needs it fails with that reason
//! instead of preparing it again.

use std::cell::RefCell;
use std::collections::HashMap;

use super::battery_election::BatteryElection;
use crate::exec::Ctx;
use crate::library::Failure;

thread_local! {
    static BUILDING: RefCell<Option<BatteryElection>> = const { RefCell::new(None) };
    static READY: RefCell<HashMap<String, BatteryElection>> = RefCell::new(HashMap::new());
    static FAILED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Makes `election` the event fixture keywords write to.
pub fn start_building(election: BatteryElection) {
    BUILDING.with(|building| *building.borrow_mut() = Some(election));
}

/// Ends the building and returns the event that was being built.
pub fn stop_building() -> Option<BatteryElection> {
    BUILDING.with(|building| building.borrow_mut().take())
}

/// Whether a shared event is being built.
pub fn building() -> bool {
    BUILDING.with(|building| building.borrow().is_some())
}

/// Runs `f` on the event fixture keywords write to: the shared one being built,
/// else the case's own `BatteryElection`.
///
/// # Errors
/// What `f` returns, or when the case has no `BatteryElection`.
pub fn with_target<R>(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BatteryElection, &mut Ctx<'_>) -> Result<R, Failure>,
) -> Result<R, Failure> {
    // Taken out for the call, so `f` holds no borrow of the cell.
    if let Some(mut building) = stop_building() {
        let result = f(&mut building, ctx);
        start_building(building);
        return result;
    }
    ctx.with_library::<BatteryElection, _>("BatteryElection", f)?
}

/// Why the shared event `name` could not be prepared, if it could not.
pub fn failure(name: &str) -> Option<String> {
    FAILED.with(|failed| failed.borrow().get(name).cloned())
}

/// Remembers why the shared event `name` could not be prepared.
pub fn fail(name: &str, reason: String) {
    FAILED.with(|failed| failed.borrow_mut().insert(name.to_string(), reason));
}

/// Whether the shared event `name` is ready.
pub fn is_ready(name: &str) -> bool {
    READY.with(|ready| ready.borrow().contains_key(name))
}

/// Keeps the prepared shared event `name`.
pub fn ready(name: &str, election: BatteryElection) {
    READY.with(|ready| ready.borrow_mut().insert(name.to_string(), election));
}

/// Runs `f` on the ready shared event `name`.
///
/// # Errors
/// `KeyError` when it is not ready.
pub fn with_ready<R>(
    name: &str,
    f: impl FnOnce(&BatteryElection) -> Result<R, Failure>,
) -> Result<R, Failure> {
    READY.with(|ready| {
        let ready = ready.borrow();
        let election = ready.get(name).ok_or_else(|| super::py::key_error(name))?;
        f(election)
    })
}

/// Removes the ready events' CLI sessions, at the end of the run.
pub fn cleanup_ready() {
    READY.with(|ready| {
        for election in ready.borrow_mut().values_mut() {
            election.cleanup();
        }
    });
}

/// Forgets every shared event: for unit tests.
#[cfg(test)]
pub fn reset() {
    BUILDING.with(|building| building.borrow_mut().take());
    READY.with(|ready| ready.borrow_mut().clear());
    FAILED.with(|failed| failed.borrow_mut().clear());
}
