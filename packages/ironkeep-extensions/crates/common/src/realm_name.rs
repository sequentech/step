// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the names of our realms say: `tenant-<tenant>` is where a tenant works, `tenant-<tenant>-event-<event>` is where
//! the voters of an election event log in. Both ids can have hyphens. The word `event` separates them, so a tenant
//! cannot have it as a part of its id.

const TENANT: &str = "tenant-";
const EVENT: &str = "event";

/// The realm of an election event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventRealm<'a> {
    pub tenant: &'a str,
    pub event: &'a str,
}

impl<'a> EventRealm<'a> {
    /// Nothing if the name is that of another realm.
    pub fn parse(realm: &'a str) -> Option<Self> {
        let (tenant, event) = split(realm.strip_prefix(TENANT)?)?;
        let is_good = !tenant.trim().is_empty() && !event.trim().is_empty();
        is_good.then_some(Self { tenant, event })
    }
}

/// The id of the tenant that works in this realm. Nothing for the realm of an event, or for a name that only looks like
/// one: nobody may take the voters of an event for administrators.
pub fn tenant_of(realm: &str) -> Option<&str> {
    let tenant = realm.strip_prefix(TENANT)?;
    let is_event = tenant.split('-').any(|part| part == EVENT);
    (!is_event && !tenant.trim().is_empty()).then_some(tenant)
}

/// What stands before and after the first part that is the word `event`.
fn split(text: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    for part in text.split('-') {
        if part == EVENT {
            let before = text.get(..at)?.strip_suffix('-')?;
            let after = text.get(at + EVENT.len()..)?.strip_prefix('-')?;
            return Some((before, after));
        }
        at += part.len() + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT_ID: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT_ID: &str = "388b3eff-e583-4a56-82b7-0ad15eaa409a";

    #[test]
    fn realms_of_events_name_the_tenant_and_the_event() {
        let long = format!("tenant-{TENANT_ID}-event-{EVENT_ID}");
        let table = [
            (long.as_str(), Some((TENANT_ID, EVENT_ID))),
            ("tenant-acme-prod-event-spring-2026", Some(("acme-prod", "spring-2026"))),
            ("tenant-acme-event-150017", Some(("acme", "150017"))),
            ("tenant-acme-event-an-event", Some(("acme", "an-event"))),
            ("tenant-acme-prod", None),
            ("tenant-acme-event", None),
            ("tenant-acme-event-", None),
            ("tenant-event-150017", None),
            ("tenant--event-150017", None),
            ("tenant-acme-events-150017", None),
            ("acme-event-150017", None),
            ("master", None),
            ("", None),
        ];
        for (name, expected) in table {
            let found = EventRealm::parse(name).map(|realm| (realm.tenant, realm.event));
            assert_eq!(found, expected, "{name}");
        }
    }

    #[test]
    fn realms_of_tenants_are_not_those_of_events() {
        let long = format!("tenant-{TENANT_ID}");
        let table = [
            (long.as_str(), Some(TENANT_ID)),
            ("tenant-acme-prod", Some("acme-prod")),
            ("tenant-", None),
            ("tenant-acme-event", None),
            ("tenant-acme-event-", None),
            ("tenant-acme-event-spring", None),
            ("acme", None),
            ("master", None),
            ("", None),
        ];
        for (name, expected) in table {
            assert_eq!(tenant_of(name), expected, "{name}");
        }
    }
}
