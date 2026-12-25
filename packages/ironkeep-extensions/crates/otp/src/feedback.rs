// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A provider that sends codes by SMS may want to hear whether they were right.
//!
//! It gives each code a name of its own. That comes after the page for the code, where nobody waits for the message, so it
//! has a record of its own too, under the id of the message: nobody who types a code meanwhile gets in its way.

use crate::challenge::{Challenge, MEMORY};
use ironkeep::{
    ik_core::{Realm, Result},
    ik_login::Turn,
    ik_web::Web,
};
use sequent_messaging::Messaging;

/// The kind of the tickets.
const REFERENCES: &str = "message-otp-sms";

/// Keeps what the provider calls the code of a message. The message is on its way, whatever becomes of this.
pub(crate) async fn note(web: &Web, realm: &Realm, message: &str, reference: &str) {
    if let Err(error) = store(web, realm, message, reference).await {
        tracing::warn!(realm = realm.name, %error, "the provider of SMS will not hear whether a code was right");
    }
}

async fn store(web: &Web, realm: &Realm, message: &str, reference: &str) -> Result<()> {
    let until = web.clock.millis().saturating_add(MEMORY);
    web.store.get().await?.insert_ticket(&realm.id, REFERENCES, message, &reference, until).await?;
    Ok(())
}

/// None if the message went another way.
async fn find(web: &Web, realm: &Realm, message: &str) -> Result<Option<String>> {
    let ticket = web.store.get().await?.ticket(&realm.id, REFERENCES, message, web.clock.millis()).await?;
    Ok(ticket.map(|ticket| ticket.data))
}

/// Tells the provider whether the last code was right. The login goes on meanwhile, whatever the answer is.
pub(crate) fn tell(turn: &Turn, challenge: &Challenge, was_right: bool) {
    let sms = &Messaging::of(&turn.web).sms;
    let Some(message) = challenge.message().filter(|_| sms.wants_feedback()) else { return };
    let (web, realm) = (turn.web.clone(), turn.realm.clone());
    turn.web.go_on(async move {
        let result = match find(&web, &realm, &message).await {
            Ok(Some(reference)) => sms.feedback(&web, &reference, was_right).await.map_err(|error| error.to_string()),
            Ok(None) => Ok(()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = result {
            tracing::warn!(realm = realm.name, error, was_right, "the provider of SMS has not heard about a code");
        }
    });
}
