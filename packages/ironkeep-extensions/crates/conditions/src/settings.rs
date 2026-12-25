// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the steps and conditions of this crate read from flows, users and logins.

use ironkeep::{
    ik_core::{Realm, mapper::attribute_values},
    ik_login::Turn,
    ik_model::Map,
    ik_store::UserRow,
};
use serde_json::Value;

/// The setting that turns the answer of a condition around.
pub(crate) const NEGATE: &str = "negate";

pub(crate) fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Whether a setting of the step whose turn it is says yes.
pub(crate) fn has(turn: &Turn, name: &str) -> bool {
    is_on(turn.setting(name))
}

/// The first value that a user has under this name, which may also be `email`, `username` and the like.
pub(crate) fn first_value(user: &UserRow, name: &str) -> Option<String> {
    attribute_values(user, name).into_iter().next()
}

/// A note of the login as text. Modules write some of them as yes or no, or as numbers.
pub(crate) fn note(turn: &Turn, name: &str) -> Option<String> {
    match turn.note::<Value>(name)? {
        Value::Null => None,
        Value::String(text) => Some(text),
        other => Some(other.to_string()),
    }
}

/// The settings of the first step with this name in the realm, in whatever flow and even if it is switched off: what
/// happens outside of the flow, such as a required action or a link, has its settings there.
pub(crate) fn of_step<'a>(realm: &'a Realm, name: &str) -> Option<&'a Map<String>> {
    let mut executions = realm.flows.iter().flat_map(|flow| &flow.executions);
    let step = executions.find(|execution| execution.authenticator.as_deref() == Some(name))?;
    realm.authenticator_config(step.config.as_deref()?)
}
