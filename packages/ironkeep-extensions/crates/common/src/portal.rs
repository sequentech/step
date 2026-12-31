// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The addresses of the voting portal.

use crate::realm_name::EventRealm;
use ironkeep::ik_core::{App, Realm, Result};

/// The client of the voting portal.
const PORTAL: &str = "voting-portal";

/// Where the voting portal takes somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortalPage {
    Login,
    Enroll,
}

/// An address of the voting portal for the election event of this realm. None if the realm is not of an election event, or
/// its portal has no address.
pub async fn portal_url(app: &App, realm: &Realm, page: PortalPage) -> Result<Option<String>> {
    let Some(portal) = app.client(realm, PORTAL).await? else { return Ok(None) };
    let root = portal.rep.root_url.as_deref().filter(|root| !root.is_empty());
    Ok(root.and_then(|root| portal_address(root, &realm.name, page)))
}

fn portal_address(root: &str, realm: &str, page: PortalPage) -> Option<String> {
    let EventRealm { tenant, event } = EventRealm::parse(realm)?;
    let page = match page {
        PortalPage::Login => "login",
        PortalPage::Enroll => "enroll",
    };
    Some(format!("{}/tenant/{tenant}/event/{event}/{page}", root.trim_end_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "11111111-2222-4333-8444-555555555555";
    const EVENT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    #[test]
    fn only_election_events_have_a_page() {
        let name = format!("tenant-{TENANT}-event-{EVENT}");
        let address = portal_address("https://vote.example.org/", &name, PortalPage::Enroll);
        let expected = format!("https://vote.example.org/tenant/{TENANT}/event/{EVENT}/enroll");
        assert_eq!(address, Some(expected));
        assert_eq!(portal_address("https://vote.example.org", "master", PortalPage::Login), None);
    }
}
