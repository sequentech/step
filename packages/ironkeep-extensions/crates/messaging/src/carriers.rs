// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The carrier for servers of developers: it sends no mail at all.

use crate::{channel::Channel, destination::mask};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        App, Realm,
        extend::{Carrier, Envelope},
        mail::MailError,
    },
    ik_model::Map,
};

/// The provider `dummy` of the option `spi-email-sender--provider`.
pub struct Dummy;

impl Carrier for Dummy {
    fn id(&self) -> &'static str {
        "dummy"
    }

    fn send<'a>(
        &'a self,
        _app: &'a App,
        realm: &'a Realm,
        _settings: &'a Map<String>,
        mail: &'a Envelope,
    ) -> BoxFuture<'a, Result<(), MailError>> {
        Box::pin(async move {
            // Not what it says: there may be a code in it.
            tracing::info!(realm = realm.name, to = mask(Channel::Email, &mail.to), "A mail was not sent, only noted");
            Ok(())
        })
    }
}
