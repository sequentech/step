// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A log entry written down with the change it records, before the log's system
//! key signs it.
//!
//! The entry is made at the time of the change by the same [`Message`] builder
//! as any other: its statement (with that time) is final. What is left is the
//! system signature, which [`MessageDraft::complete`] adds later. A person's
//! entry keeps the signature they made at the time of the change; the system's
//! own entry has no signature until then.

use crate::messages::message::{Message, SigningData};
use crate::messages::newtypes::Timestamp;
use crate::messages::statement::Statement;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use voting_crypto::signing::{Signature, SigningKey, VerificationKey};

/// The signature a person made over a draft's statement.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DraftSignature {
    /// Their public key (DER in base64).
    pub public_key: String,
    /// Their signature (base64).
    pub signature: String,
}

/// See the module documentation.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MessageDraft {
    pub statement: Statement,
    #[serde(
        default,
        with = "base64_bytes",
        skip_serializing_if = "Option::is_none"
    )]
    pub artifact: Option<Vec<u8>>,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub election_id: Option<String>,
    pub area_id: Option<String>,
    /// Who signed it already; `None` for the system's own entry.
    pub sender: Option<DraftSignature>,
}

impl MessageDraft {
    /// The system's own entry, as `build` makes it. It is signed only when it is
    /// completed: `build` gets a key made for this call and thrown away.
    pub fn of_the_system(build: impl FnOnce(&SigningData) -> Result<Message>) -> Result<Self> {
        let drafting = SigningKey::generate()?;
        Self::from_message(
            build(&SigningData::new(drafting.clone(), "", drafting))?,
            false,
        )
    }

    /// The entry `build` makes, signed now by the person `sender` is the key of.
    pub fn signed_by(
        sender: &SigningKey,
        build: impl FnOnce(&SigningData) -> Result<Message>,
    ) -> Result<Self> {
        Self::from_message(
            build(&SigningData::new(sender.clone(), "", sender.clone()))?,
            true,
        )
    }

    fn from_message(message: Message, keep_sender: bool) -> Result<Self> {
        // Never a ballot's entry: those name their ballot and their pseudonym.
        ensure!(
            message.ballot_id.is_none() && message.sender.name.is_empty(),
            "A voter's ballot entry can't be drafted"
        );
        let sender = keep_sender
            .then(|| {
                anyhow::Ok(DraftSignature {
                    public_key: message.sender.pk.to_b64_string()?,
                    signature: message.sender_signature.to_b64_string()?,
                })
            })
            .transpose()?;
        Ok(MessageDraft {
            statement: message.statement,
            artifact: message.artifact,
            user_id: message.user_id,
            username: message.username,
            election_id: message.election_id,
            area_id: message.area_id,
            sender,
        })
    }

    /// When it happened: its statement's time.
    pub fn timestamp(&self) -> Timestamp {
        self.statement.head.timestamp
    }

    /// The message, with the system signature of `sd` added now. A person's
    /// signature is checked first and kept as it is: one that doesn't verify
    /// over this statement is refused, never made again.
    pub fn complete(&self, sd: &SigningData) -> Result<Message> {
        let Some(sender) = &self.sender else {
            return sd.system_message(
                self.statement.clone(),
                self.artifact.clone(),
                self.user_id.clone(),
                self.username.clone(),
                self.election_id.clone(),
                self.area_id.clone(),
            );
        };
        let mut message = sd.attest(
            self.statement.clone(),
            "",
            VerificationKey::from_b64_string(&sender.public_key)
                .context("The sender's public key is unreadable")?,
            Signature::from_b64_string(&sender.signature)
                .context("The sender's signature is unreadable")?,
            self.user_id.clone(),
            self.username.clone(),
        )?;
        message.artifact = self.artifact.clone();
        message.election_id = self.election_id.clone();
        message.area_id = self.area_id.clone();
        Ok(message)
    }
}

/// Bytes as base64 text (a JSON array of numbers takes several times more).
mod base64_bytes {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => s.serialize_some(&STANDARD.encode(bytes)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|text| STANDARD.decode(text).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::newtypes::*;
    use voting_crypto::RecordSerialize;

    const AT: u64 = 1_800_000_000;

    fn open(sd: &SigningData) -> Result<Message> {
        Message::election_open_message(
            EventIdString("event".into()),
            Some(ElectionIdString(Some("election".into()))),
            None,
            VotingChannelString("ONLINE".into()),
            sd,
            Some("admin-id".into()),
            Some("admin".into()),
        )
    }

    fn reconciliation(sd: &SigningData) -> Result<Message> {
        Message::external_reconciliation_message(
            EventIdString("event".into()),
            ExternalReconciliationKind::ChangesApplied,
            ExternalReconciliationSequenceString("1".into()),
            ExternalReconciliationGeneratedAtString("2".into()),
            ExternalReconciliationInputHashString("in".into()),
            ExternalReconciliationOutputHashString(Some("out".into())),
            Some(vec![0, 1, 254, 255]),
            sd,
            None,
            None,
        )
    }

    /// As it is kept: written as JSON and read back.
    fn kept(draft: &MessageDraft) -> MessageDraft {
        serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap()
    }

    #[test]
    fn a_persons_draft_becomes_the_entry_a_direct_post_would_have_made() {
        let admin = SigningKey::generate().unwrap();
        let system = SigningKey::generate().unwrap();
        let sd = SigningData::new(admin.clone(), "", system.clone());
        let direct = crate::with_timestamp(AT, || open(&sd)).unwrap();
        let draft = crate::with_timestamp(AT, || MessageDraft::signed_by(&admin, open)).unwrap();
        assert_eq!(draft.timestamp(), AT);
        // Completed later, with the system's signer only.
        let board = SigningData::new(system.clone(), "", system.clone());
        let completed = kept(&draft).complete(&board).unwrap();
        assert_eq!(
            completed.record_serialize().unwrap(),
            direct.record_serialize().unwrap()
        );
        completed
            .verify(&VerificationKey::from_sk(&system).unwrap())
            .unwrap();
    }

    #[test]
    fn the_systems_draft_is_unsigned_until_it_is_completed_and_keeps_its_artifact() {
        let system = SigningKey::generate().unwrap();
        let sd = SigningData::new(system.clone(), "", system.clone());
        let direct = crate::with_timestamp(AT, || reconciliation(&sd)).unwrap();
        let draft =
            crate::with_timestamp(AT, || MessageDraft::of_the_system(reconciliation)).unwrap();
        assert_eq!(draft.sender, None);
        let completed = kept(&draft).complete(&sd).unwrap();
        assert_eq!(completed.artifact.as_deref(), Some(&[0, 1, 254, 255][..]));
        assert_eq!(
            completed.record_serialize().unwrap(),
            direct.record_serialize().unwrap()
        );
    }

    #[test]
    fn a_changed_draft_or_anothers_key_is_never_completed() {
        let admin = SigningKey::generate().unwrap();
        let system = SigningKey::generate().unwrap();
        let sd = SigningData::new(system.clone(), "", system);
        let draft = MessageDraft::signed_by(&admin, open).unwrap();
        assert!(draft.complete(&sd).is_ok());
        let mut moved = draft.clone();
        moved.statement.head.timestamp += 1;
        assert!(moved.complete(&sd).is_err());
        let mut foreign = draft.clone();
        foreign.sender.as_mut().unwrap().public_key =
            VerificationKey::from_sk(&SigningKey::generate().unwrap())
                .unwrap()
                .to_b64_string()
                .unwrap();
        assert!(foreign.complete(&sd).is_err());
    }

    #[test]
    fn a_ballots_entry_is_never_drafted() {
        let vote = |sd: &SigningData| {
            Message::cast_vote_message(
                EventIdString("event".into()),
                ElectionIdString(Some("election".into())),
                PseudonymHash(voting_crypto::hash::HashWrapper::new([1; 64])),
                CastVoteHash(voting_crypto::hash::HashWrapper::new([2; 64])),
                sd,
                VoterIpString(String::new()),
                VoterCountryString(String::new()),
                None,
                None,
                "area".into(),
            )
        };
        assert!(MessageDraft::of_the_system(vote).is_err());
    }
}
