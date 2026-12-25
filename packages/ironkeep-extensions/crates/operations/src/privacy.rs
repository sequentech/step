// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the server itself never writes down about voters: from where they come. The realm of an election event keeps
//! neither addresses nor browsers, in its events and its sessions. The electoral log and those who look into fraud have
//! their own ways to what they need.

use crate::{details::safe_error, details::safe_value, log::Log, representation};
use ironkeep::{
    ik_core::{
        Realm,
        event::{AdminEvent, Event},
        extend::Discretion,
    },
    ik_model::Map,
};

/// The details of an event that say nothing about the place or the device.
const KEPT: [&str; 13] = [
    "auth_method",
    "auth_type",
    "credential_type",
    "identity_provider",
    "identity_provider_identity",
    "username",
    "email",
    "remember_me",
    "response_type",
    "response_mode",
    "grant_type",
    "consent",
    "registration_method",
];

pub struct Privacy;

fn is_private(realm: &Realm) -> bool {
    Log::of(&realm.name).is_election()
}

impl Discretion for Privacy {
    fn event(&self, realm: &Realm, event: &mut Event) {
        if is_private(realm) {
            event.ip = None;
            event.error = event.error.take().map(|error| safe_error(&error).to_owned());
            hide(&mut event.details);
        }
    }

    fn admin_event(&self, realm: &Realm, event: &mut AdminEvent) {
        if is_private(realm) {
            event.actor.ip = None;
            event.representation = event.representation.take().map(representation::for_election);
            hide(&mut event.details);
        }
    }

    fn keeps_origin(&self, realm: &Realm) -> bool {
        !is_private(realm)
    }
}

fn hide(details: &mut Map<String>) {
    details.retain(|name, _| KEPT.contains(&name.as_str()));
    for value in details.values_mut() {
        *value = safe_value(value).to_owned();
    }
}
