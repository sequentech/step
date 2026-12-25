// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Notices: what people should know about their application or their account. A notice goes to the channel of the account
//! and never to another one instead.

use crate::{
    channel::{Channel, Courier, Purpose, Reason, Recipient, State},
    destination::mask,
    mail::{Confirmation, Mail, list},
    post::{NotSent, Post, Sent},
    sender::{Content, Message, Sender},
    voter::{Source, VoterChannel, elections, shape},
};
use ironkeep::{ik_core::text::Texts, ik_crypto::random, ik_store::UserRow};
use sequent_common::{
    Notes,
    names::{note, user},
};

/// Something to tell somebody.
#[derive(Clone, Debug)]
pub struct Notice {
    /// The key of the text. Senders know their templates by it too.
    pub key: String,
    pub args: Vec<String>,
    /// The arguments for an SMS of this server, if they are others.
    pub sms_args: Option<Vec<String>>,
    pub mail: Mail,
}

/// Who gets a notice.
#[derive(Clone, Debug)]
pub struct NoticeTo {
    pub channel: Option<VoterChannel>,
    pub elections: Vec<String>,
    /// The id of the account.
    pub voter: Option<String>,
    /// How the account says which channel it has, even if that one cannot be used.
    pub shape: Source,
}

/// How this server sends to accounts that have no channel: with the courier of a step, to what it knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ours {
    pub courier: Courier,
    pub email: Option<String>,
    pub number: Option<String>,
}

/// Which way a notice takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Sender,
    Ours(Ours),
    Nowhere(Reason),
}

/// What became of a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeOutcome {
    pub state: State,
    pub reason: Option<String>,
    /// For [`crate::post::record`].
    pub sent: Vec<Sent>,
}

impl NoticeOutcome {
    /// Whether the notice is on its way, as far as anybody knows.
    pub fn is_on_its_way(&self) -> bool {
        self.state != State::Failed
    }

    /// Why not, for the log.
    pub fn failure(&self) -> &str {
        self.reason.as_deref().unwrap_or_else(|| self.state.name())
    }
}

impl NoticeTo {
    /// Somebody whom nobody can reach.
    pub fn none() -> Self {
        Self { channel: None, elections: Vec::new(), voter: None, shape: Source::Legacy }
    }

    pub fn of_user(user: Option<&UserRow>) -> Self {
        user.map_or_else(Self::none, |user| Self {
            channel: VoterChannel::of(user),
            elections: elections(user).into_iter().collect(),
            voter: Some(user.id.clone()),
            shape: shape(&user.attributes.0),
        })
    }

    /// Somebody who enrolls: what they have verified, else what they wrote into the form. `mobile` is the note with the
    /// number for SMS.
    pub fn of_enrollment(notes: &impl Notes, mobile: &str) -> Self {
        let channel = enrollment_channel(notes, mobile);
        let shape = channel.as_ref().map_or(Source::Legacy, |channel| channel.source);
        Self { channel, elections: Vec::new(), voter: notes.text(note::USER_ID), shape }
    }

    /// The way of a notice. `configured` is that of the realm, for accounts that say nothing about channels.
    pub fn route(&self, sender: Sender<'_>, configured: Ours) -> Route {
        if configured.courier != Courier::Chosen && self.shape == Source::Legacy {
            return Route::Ours(configured);
        }
        let Some(channel) = &self.channel else {
            // A sender writes down that nobody could be reached.
            return if sender.channels().is_empty() { Route::Nowhere(Reason::NoContactChannel) } else { Route::Sender };
        };
        let destination = || Some(channel.destination.clone());
        match channel.channel {
            known if sender.delivers(known) => Route::Sender,
            Channel::Email => Route::Ours(Ours { courier: Courier::Email, email: destination(), number: None }),
            Channel::Sms => Route::Ours(Ours { courier: Courier::Sms, email: None, number: destination() }),
            _ => Route::Nowhere(Reason::NoSender),
        }
    }
}

fn enrollment_channel(notes: &impl Notes, mobile: &str) -> Option<VoterChannel> {
    let (email, number) = (notes.filled(note::EMAIL), notes.filled(mobile));
    let Some(channel) = notes.text(note::VERIFIED_CHANNEL).as_deref().and_then(Channel::parse) else {
        let mail = email.map(|email| (Channel::Email, email));
        let (channel, destination) = mail.or_else(|| Some((Channel::Sms, number?)))?;
        return Some(VoterChannel::new(channel, destination, Source::Legacy));
    };
    if channel == Channel::Messenger {
        let (id, page) = (notes.filled(note::VERIFIED_MESSENGER_ID)?, notes.filled(note::VERIFIED_MESSENGER_PAGE)?);
        return Some(VoterChannel::messenger(id, page, Source::Recorded));
    }
    let written = match channel {
        Channel::Email => email,
        Channel::Sms => number,
        _ => None,
    };
    let destination = notes.filled(note::VERIFIED_DESTINATION).or(written)?;
    Some(VoterChannel::new(channel, destination, Source::Recorded))
}

impl Notice {
    /// Somebody could sign up. `number` is what they left for SMS.
    pub fn confirmed(texts: &Texts, about: &Confirmation<'_>, number: Option<&str>) -> Self {
        let key = if about.is_kiosk { "messageSuccessSmsKiosk" } else { "messageSuccessSms" };
        let args = |name: &str| vec![about.login_url.to_owned(), name.to_owned()];
        Self {
            key: key.to_owned(),
            args: args(about.username),
            sms_args: number.map(|number| args(number.trim())),
            mail: Mail::confirmed(texts, about),
        }
    }

    /// An application waits for somebody who looks at it. `reason` is the key of a text.
    pub fn pending(texts: &Texts, realm: &str, reason: &str, fields: &[(String, String)]) -> Self {
        let reason = texts.get(reason, &[]).trim().to_owned();
        let mail = Mail::pending(texts, realm, &reason, fields);
        Self { key: "messagePendingSms".to_owned(), args: vec![reason, list(fields)], sms_args: None, mail }
    }

    /// An application was turned down.
    pub fn rejected(texts: &Texts, realm: &str, reason: &str, fields: &[(String, String)]) -> Self {
        let reason = texts.get(reason, &[]).trim().to_owned();
        let mail = Mail::rejected(texts, realm, &reason, fields);
        Self { key: "messageRejectedSms".to_owned(), args: vec![reason, list(fields)], sms_args: None, mail }
    }

    /// The account has another contact now, on this channel. It goes to the old one.
    pub fn contact_changed(texts: &Texts, organization: &str, channel: Channel) -> Self {
        let channel = texts.get(channel.label_key(), &[]).into_owned();
        let mail = Mail::contact_changed(texts, organization, &channel);
        let key = "contactChanged.notice.text".to_owned();
        Self { key, args: vec![organization.to_owned(), channel], sms_args: None, mail }
    }
}

impl Post<'_> {
    /// Sends a notice. An error is one of this server; the failure of another sender is part of the outcome.
    pub async fn send_notice(
        &self,
        to: &NoticeTo,
        configured: Ours,
        notice: &Notice,
        recipient: Option<Recipient>,
    ) -> Result<NoticeOutcome, NotSent> {
        match to.route(self.sender(), configured) {
            Route::Sender => Ok(self.notice_by_sender(to, notice, recipient).await),
            Route::Ours(ours) => self.notice_from_here(&ours, notice).await,
            Route::Nowhere(reason) => {
                tracing::warn!(key = notice.key, %reason, "A notice was not sent");
                Ok(nowhere(to, reason))
            }
        }
    }

    async fn notice_by_sender(&self, to: &NoticeTo, notice: &Notice, recipient: Option<Recipient>) -> NoticeOutcome {
        let args: Vec<&str> = notice.args.iter().map(String::as_str).collect();
        let text = self.texts.get(&notice.key, &args).into_owned();
        let content = Content { text, template_parameters: notice.args.clone(), ..Content::default() };
        let channel = to.channel.as_ref();
        let is_mail = channel.is_some_and(|channel| channel.channel == Channel::Email);
        let content = if is_mail { content.with_mail(&notice.mail) } else { content };
        let receipt = self
            .hand_over(Message {
                voter_id: to.voter.as_deref(),
                channel: channel.map(|channel| channel.channel),
                destination: channel.map(|channel| channel.destination.as_str()),
                content: &content,
                logical_key: &format!("notice:{}", random::uuid()),
                template_key: &notice.key,
                election_ids: Some(&to.elections),
                recipient,
                ..self.message(Purpose::Notice)
            })
            .await;
        NoticeOutcome { state: receipt.state, reason: receipt.reason, sent: Vec::new() }
    }

    async fn notice_from_here(&self, ours: &Ours, notice: &Notice) -> Result<NoticeOutcome, NotSent> {
        let filled =
            |text: &Option<String>| text.as_deref().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        let mut sent = Vec::new();
        if let Some(address) = filled(&ours.email).filter(|_| ours.courier.has_mail()) {
            self.mail(&address, &notice.mail).await?;
            sent.push(Sent::ours(Channel::Email, &address));
        }
        if let Some(number) = filled(&ours.number).filter(|_| ours.courier.has_sms()) {
            let args = notice.sms_args.as_ref().unwrap_or(&notice.args);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            self.sms(&number, &notice.key, &args).await?;
            sent.push(Sent::ours(Channel::Sms, &number));
        }
        Ok(NoticeOutcome { state: State::Accepted, reason: None, sent })
    }
}

fn nowhere(to: &NoticeTo, reason: Reason) -> NoticeOutcome {
    let channel = to.channel.as_ref();
    let reason = Some(reason.to_string());
    let sent = Sent {
        channel: channel.map(|channel| channel.channel),
        to: channel.map(|channel| mask(channel.channel, &channel.destination)).unwrap_or_default(),
        message_id: None,
        state: State::Failed,
        reason: reason.clone(),
    };
    NoticeOutcome { state: State::Failed, reason, sent: vec![sent] }
}

/// The note or attribute with the number for SMS, unless a setting names another one.
pub const MOBILE: &str = user::MOBILE_NUMBER;
