// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether people can change the channel of their account by themselves, and to which ones.

use crate::{
    channel::{Channel, Courier, Purpose, Reason},
    offer::{Offer, Unknown},
    sender::Sender,
    voter::elections,
};
use ironkeep::{
    ik_core::{
        Realm,
        flow::{Execution, Requirement},
    },
    ik_store::UserRow,
};
use sequent_common::names::setting;
use std::collections::HashSet;

/// The step that sends codes.
const CODE_STEP: &str = "message-otp-authenticator";

/// The channels that a user can change to. An empty list is never the answer.
pub fn for_user(realm: &Realm, sender: Sender<'_>, user: &UserRow) -> Result<Vec<Channel>, Reason> {
    let offer = Offer::of(realm).ok_or(Reason::NotOfferedForCodes)?;
    check_code_steps(realm)?;
    let mut channels = offer.channels_for(Purpose::Otp, &elections(user), Unknown::EveryChannel);
    channels.retain(|channel| sender.is_deliverable(*channel));
    if channels.is_empty() { Err(Reason::NotOfferedForCodes) } else { Ok(channels) }
}

/// The channels for codes that the election event has, for pages that do not know yet who asks.
pub fn for_event(realm: &Realm) -> Result<Vec<Channel>, Reason> {
    let Some(offer) = Offer::of(realm) else { return Ok(Vec::new()) };
    check_code_steps(realm)?;
    Ok(offer.with_purpose(Purpose::Otp))
}

/// If a step sends codes somewhere else than to the channel of the user, a change would lock people out or prove nothing.
pub fn check_code_steps(realm: &Realm) -> Result<(), Reason> {
    let steps = code_steps_elsewhere(realm);
    if steps.is_empty() {
        return Ok(());
    }
    tracing::info!(realm = realm.name, ?steps, "Nobody can change their channel: these steps send codes elsewhere");
    Err(Reason::CodeStepMissesChannel)
}

/// The ids of the steps in use that send codes with a courier of their own.
fn code_steps_elsewhere(realm: &Realm) -> Vec<&str> {
    let mut steps = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting: Vec<&str> =
        realm.flows.iter().filter(|flow| flow.top_level).map(|flow| flow.id.as_str()).collect();
    while let Some(id) = waiting.pop() {
        let Some(flow) = realm.flow(id).filter(|_| seen.insert(id)) else { continue };
        for execution in flow.executions.iter().filter(|one| one.requirement != Requirement::Disabled) {
            waiting.extend(execution.flow.as_deref());
            let is_code_step = execution.authenticator.as_deref() == Some(CODE_STEP);
            if is_code_step && !sends_to_channel(realm, execution) {
                steps.push(execution.id.as_str());
            }
        }
    }
    steps
}

fn sends_to_channel(realm: &Realm, step: &Execution) -> bool {
    let config = step.config.as_deref().and_then(|id| realm.authenticator_config(id));
    let courier = config.and_then(|config| config.get(setting::MESSAGE_COURIER));
    matches!(Courier::parse(courier.map(String::as_str)), Some(Courier::Chosen | Courier::None))
}
