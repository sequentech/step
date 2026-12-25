// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! To which log the events of a realm belong: its name says it.

const TENANT: &str = "tenant-";
const EVENT: &str = "-event-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Log<'a> {
    /// `tenant-<uuid>-event-<uuid>`: the log of that election event.
    Election { tenant: &'a str, event: &'a str },
    /// `tenant-<uuid>`: the log of the tenant.
    Tenant(&'a str),
    /// Of any other realm, such as `master`, nothing is written.
    Nobody,
}

impl<'a> Log<'a> {
    pub fn of(realm: &'a str) -> Self {
        let Some(rest) = realm.strip_prefix(TENANT) else { return Self::Nobody };
        // The first one counts, as everywhere in the platform.
        match rest.split_once(EVENT) {
            Some((tenant, event)) => Self::Election { tenant, event },
            None if is_uuid(rest) => Self::Tenant(rest),
            None => Self::Nobody,
        }
    }

    /// Whether voters log in here: nothing that an ordinary log keeps may say from where they do it.
    pub const fn is_election(self) -> bool {
        matches!(self, Self::Election { .. })
    }

    pub const fn tenant(self) -> &'a str {
        match self {
            Self::Election { tenant, .. } | Self::Tenant(tenant) => tenant,
            Self::Nobody => "",
        }
    }

    pub const fn event(self) -> &'a str {
        match self {
            Self::Election { event, .. } => event,
            Self::Tenant(_) | Self::Nobody => "",
        }
    }
}

/// Whether this is a UUID as everybody writes it, in letters of any case.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(place, byte)| match place {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const E: &str = "6f1c3a6e-2a61-4d6b-9a52-3f0f8a3c2b10";

    #[test]
    fn names_of_realms() {
        assert_eq!(Log::of(&format!("tenant-{T}-event-{E}")), Log::Election { tenant: T, event: E });
        assert_eq!(Log::of(&format!("tenant-{T}")), Log::Tenant(T));
        let others = ["master", "tenant-", "tenant-acme", &format!("tenant-{T}-copy"), &format!("event-{E}"), ""];
        for name in others {
            assert_eq!(Log::of(name), Log::Nobody, "{name}");
        }
    }
}
