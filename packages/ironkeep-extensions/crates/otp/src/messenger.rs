// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Codes by Messenger. A page of Messenger can only write to people who have written to it, so our page has a link to a chat
//! in which they get the code. Nobody types the contact: once the code was right, the sender says which account got it.

use crate::{
    send::{Message, Target},
    settings::Settings,
};
use ironkeep::{
    ik_core::{Result, profile::By},
    ik_login::Turn,
};
use sequent_common::names::note;
use sequent_messaging::{
    Channel, Code, CodeTo, Offer, Post, Source, VoterChannel,
    codes::page_change,
    contacts::{holders, reconnect_messenger},
    post::{challenge_digest, session_digest},
    sender::{LinkState, LinkStatus},
};
use serde::{Deserialize, Serialize};
use std::{fmt, result::Result as Outcome};

/// The texts for whoever has not got the code in a chat of their own, and for whoever is not the first with this account.
const NOT_CONFIRMED: &str = "messageOtp.messenger.notConfirmed";
const IN_USE: &str = "resetAppOtp.auth.error.maxReceiverReuse";

/// The chat with a code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Chat {
    /// Of the code.
    pub id: String,
    pub reference: String,
    /// Opens it. Whoever does that gets the code.
    pub address: String,
    /// The page of Messenger that the election event has now, if the user has an account at another one.
    pub reconnects: Option<String>,
    pub state: LinkState,
}

impl fmt::Debug for Chat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Chat({:?})", self.state)
    }
}

/// Who has got a code: the id of their account at a page of Messenger.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Account {
    id: String,
    page: Option<String>,
}

/// Whether the code goes into a chat.
pub(crate) fn is_for(targets: &[Target]) -> bool {
    matches!(targets, [target] if target.name() == Channel::Messenger)
}

/// Whether the user has to connect to another page of Messenger, and has not said the password yet. Otherwise whoever knows
/// a name could connect an account of their own to it.
pub(crate) fn needs_password(turn: &Turn) -> bool {
    let known = turn.user().and_then(VoterChannel::of);
    !turn.is_proven() && known.is_some_and(|known| page_change(&turn.realm, &known).is_some())
}

/// Asks the sender for a chat with the code of the message. None if there is none: the log says why.
pub(crate) async fn open(turn: &Turn, message: &Message) -> Option<Chat> {
    let crate::send::Channel::Chosen(channel) = &message.target.channel else { return None };
    if message.proof.is_link || needs_password(turn) {
        return None;
    }
    let code = Code {
        id: &message.proof.id,
        secret: message.proof.secret.expose(),
        is_link: false,
        seconds: message.seconds,
        until: message.until,
    };
    let session = session_digest(&message.login);
    let to = CodeTo::Channel { channel, session: &session, may_reconnect: turn.is_proven() };
    let sent = Post::of(turn).send_code(message.user.as_ref(), message.voter.as_deref(), to, code).await;
    let link = sent.ok()?.link?;
    let (id, state) = (message.proof.id.clone(), LinkState::Pending);
    Some(Chat { id, reference: link.reference, address: link.address, reconnects: link.reconnects, state })
}

/// How far the user got in the chat. If the sender does not answer, it is what was known before.
pub(crate) async fn state(turn: &Turn, chat: &Chat) -> LinkState {
    let (post, session) = (Post::of(turn), session_digest(turn.id()));
    let challenge = challenge_digest(&session, &chat.id);
    let link = post.link(&chat.reference, &session, &challenge);
    post.sender().link_status(&turn.web, &link).await.map_or(chat.state, |status| status.state)
}

/// The account that got the code, or the text for the page. A user who logs in must have got it with their own account.
pub(crate) async fn confirm(
    turn: &mut Turn,
    settings: &Settings,
    chat: Option<&Chat>,
) -> Result<Outcome<Account, &'static str>> {
    let Some(chat) = chat else { return Ok(Err(NOT_CONFIRMED)) };
    let status = {
        let (post, session) = (Post::of(turn), session_digest(turn.id()));
        let challenge = challenge_digest(&session, &chat.id);
        post.sender().confirm_link(&turn.web, &post.link(&chat.reference, &session, &challenge)).await
    };
    let Some(account) = status.ok().and_then(confirmed) else { return Ok(Err(NOT_CONFIRMED)) };
    if settings.is_deferred {
        return Ok(Ok(account));
    }
    if let Some(page) = &chat.reconnects {
        return reconnect(turn, settings, account, page).await;
    }
    let known = turn.user().and_then(VoterChannel::of).filter(|known| known.channel == Channel::Messenger);
    let is_own =
        known.is_some_and(|known| (known.destination, known.page) == (account.id.clone(), account.page.clone()));
    Ok(if is_own { Ok(account) } else { Err(NOT_CONFIRMED) })
}

fn confirmed(status: LinkStatus) -> Option<Account> {
    let filled = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    let id = filled(status.page_scoped_id).filter(|_| status.state == LinkState::Confirmed)?;
    Some(Account { id, page: filled(status.page_id) })
}

/// Writes the account at the new page into the user, if nobody else has it.
async fn reconnect(
    turn: &mut Turn,
    settings: &Settings,
    account: Account,
    page: &str,
) -> Result<Outcome<Account, &'static str>> {
    let now = Offer::of(&turn.realm).and_then(|offer| Some(offer.messenger_page()?.id.clone()));
    let (Some(user), Some(page)) = (
        turn.user().map(|user| user.id.clone()),
        account.page.clone().filter(|own| own == page && now.as_ref() == Some(own)),
    ) else {
        return Ok(Err(NOT_CONFIRMED));
    };
    let mut others = holders(&turn.web, &turn.realm, Channel::Messenger, &account.id, &settings.phone).await?;
    others.remove(&user);
    if !others.is_empty() {
        return Ok(Err(IN_USE));
    }
    let change = |user: &mut _| {
        reconnect_messenger(user, &account.id, &page);
        Ok(())
    };
    // The code has shown whose the account is, so it is written like what a mapper brings.
    let (_, user) = turn.web.update_user(&turn.realm, By::Mapper, &user, change).await?;
    turn.set_user(user);
    turn.detail("messenger", "reconnected");
    Ok(Ok(account))
}

impl Account {
    /// As the count of those with the same contact takes it.
    pub(crate) fn target(&self) -> Target {
        VoterChannel::messenger(self.id.as_str(), self.page.clone().unwrap_or_default(), Source::Recorded).into()
    }

    /// For the end of the enrollment, which writes it into the new user.
    pub(crate) fn note(&self, turn: &mut Turn) {
        turn.set_note(note::VERIFIED_MESSENGER_ID, &self.id);
        if let Some(page) = &self.page {
            turn.set_note(note::VERIFIED_MESSENGER_PAGE, page);
        }
    }
}

/// What the page says around the link: who writes, why that is needed, and how far it got.
pub(crate) fn words(turn: &Turn, chat: &Chat) -> String {
    let text = |key: &str, args: &[&str]| turn.texts.get(key, args).into_owned();
    let offer = Offer::of(&turn.realm);
    let page = offer.as_ref().and_then(Offer::messenger_page);
    let intro =
        page.map(|page| text("messageOtp.messenger.introPage", &[turn.realm.display_name(), page.display_name()]));
    let again = chat.reconnects.as_ref().map(|_| text("messageOtp.messenger.reconnect", &[]));
    let state = match chat.state {
        LinkState::Pending => "messageOtp.messenger.pending",
        LinkState::CodeSent | LinkState::Confirmed => "messageOtp.messenger.codeSent",
        LinkState::Expired | LinkState::Replaced => "messageOtp.messenger.expired",
    };
    let help = Some(text("messageOtp.messenger.getStarted", &[]));
    [intro, again, help, Some(text(state, &[]))].into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// Whether the link still opens the chat.
pub(crate) fn is_open(chat: &Chat) -> bool {
    !matches!(chat.state, LinkState::Expired | LinkState::Replaced)
}
