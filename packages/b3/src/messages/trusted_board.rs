// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use rayon::{prelude::*, ThreadPool};
use std::collections::HashMap;
use strand::{
    context::Ctx,
    serialization::{StrandDeserialize, StrandSerialize},
    signature::StrandSignaturePk,
};

use super::{
    artifact::Configuration,
    message::Message,
    newtypes::*,
    statement::{Statement, StatementType},
};

#[cfg(test)]
mod cost_tests;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod synthetic;
#[cfg(test)]
mod tests;

/// A board configuration is usable only under an independently trusted manager key.
pub enum BoardConfigurationState<C: Ctx> {
    Missing,
    Trusted(Box<Configuration<C>>),
    Foreign,
}

pub fn configuration_state<C: Ctx>(
    messages: &[Message],
    manager: &StrandSignaturePk,
) -> BoardConfigurationState<C> {
    let configs: Vec<_> = messages
        .iter()
        .filter(|m| matches!(m.statement, Statement::Configuration(..)))
        .collect();
    if configs.is_empty() {
        return BoardConfigurationState::Missing;
    }
    if configs.len() != 1 {
        return BoardConfigurationState::Foreign;
    }
    let message = configs[0];
    let config = message
        .artifact
        .as_ref()
        .and_then(|bytes| Configuration::<C>::strand_deserialize(bytes).ok());
    match config {
        Some(config)
            if config.is_valid()
                && &config.protocol_manager == manager
                && message.verify(&config).is_ok() =>
        {
            BoardConfigurationState::Trusted(Box::new(config))
        }
        _ => BoardConfigurationState::Foreign,
    }
}

/// Verify a message against an already trusted configuration.
pub fn verify_message<C: Ctx>(message: &Message, config: &Configuration<C>) -> Result<()> {
    let config_hash = strand::hash::hash(&config.strand_serialize()?)?;
    verify_message_with(message, config, &config_hash)
}

/// `verify_message`, with the configuration's hash (`strand::hash::hash` of
/// its serialization) computed once by the caller instead of once per message.
pub fn verify_message_with<C: Ctx>(
    message: &Message,
    config: &Configuration<C>,
    config_hash: &[u8],
) -> Result<()> {
    let signer_position = message.verify_signer(config, config_hash)?;
    if !matches!(
        message.statement,
        Statement::Configuration(..) | Statement::Ballots(..)
    ) && signer_position == PROTOCOL_MANAGER_INDEX
    {
        return Err(anyhow!(
            "Trustee statement must be signed by a configured trustee"
        ));
    }
    Ok(())
}

/// The board's configuration, provided it is the single one and is signed by
/// the trusted manager.
fn trusted_configuration<C: Ctx>(
    messages: &[Message],
    manager: &StrandSignaturePk,
) -> Result<Configuration<C>> {
    match configuration_state(messages, manager) {
        BoardConfigurationState::Trusted(config) => Ok(*config),
        BoardConfigurationState::Missing => Err(anyhow!("Board configuration is missing")),
        BoardConfigurationState::Foreign => Err(anyhow!(
            "Board configuration does not match the trusted manager"
        )),
    }
}

/// Verify every row before any row can contribute to ceremony state or results.
pub fn verify_board<C: Ctx>(
    messages: &[Message],
    manager: &StrandSignaturePk,
) -> Result<Configuration<C>> {
    let config = trusted_configuration(messages, manager)?;
    for message in messages {
        verify_message(message, &config)?;
    }
    Ok(config)
}

/// `verify_board`, with the rows checked in parallel on `pool`. Same result
/// and same error: every row is verified, and when several are invalid the
/// error is the one of the first of them in board order, whichever thread
/// gets to a fault first. The pool is explicit so that a large board is never
/// checked on rayon's global pool by accident.
pub fn verify_board_in_pool<C: Ctx>(
    messages: &[Message],
    manager: &StrandSignaturePk,
    pool: &ThreadPool,
) -> Result<Configuration<C>> {
    let config = trusted_configuration(messages, manager)?;
    let config_hash = strand::hash::hash(&config.strand_serialize()?)?;
    let first_error = pool.install(|| {
        messages
            .par_iter()
            .map(|message| verify_message_with(message, &config, &config_hash))
            .find_first(|verified| verified.is_err())
    });
    if let Some(error) = first_error {
        error?;
    }
    Ok(config)
}

/// What the later steps of a tally read from every board message, whatever
/// its kind: its sender's name, kind, batch and timestamp. A few hundred bytes
/// smaller than the message, whose statement is as large as the largest kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageSummary {
    pub sender_name: String,
    pub kind: StatementType,
    pub batch: BatchNumber,
    pub timestamp: Timestamp,
}

impl From<&Message> for MessageSummary {
    fn from(message: &Message) -> Self {
        MessageSummary {
            sender_name: message.sender.name.clone(),
            kind: message.statement.get_kind(),
            batch: message.statement.get_batch_number(),
            timestamp: message.statement.get_timestamp(),
        }
    }
}

/// The parts of a board message that logs and progress reports read, for
/// code that reads them from whole messages or from summaries alike.
pub trait BoardEntry {
    fn sender_name(&self) -> &str;
    fn kind(&self) -> StatementType;
    fn batch(&self) -> BatchNumber;
    fn timestamp(&self) -> Timestamp;
}

impl BoardEntry for Message {
    fn sender_name(&self) -> &str {
        &self.sender.name
    }
    fn kind(&self) -> StatementType {
        self.statement.get_kind()
    }
    fn batch(&self) -> BatchNumber {
        self.statement.get_batch_number()
    }
    fn timestamp(&self) -> Timestamp {
        self.statement.get_timestamp()
    }
}

impl BoardEntry for MessageSummary {
    fn sender_name(&self) -> &str {
        &self.sender_name
    }
    fn kind(&self) -> StatementType {
        self.kind.clone()
    }
    fn batch(&self) -> BatchNumber {
        self.batch
    }
    fn timestamp(&self) -> Timestamp {
        self.timestamp
    }
}

/// A board read with `BoardReader`: every message verified, as by
/// `verify_board`.
pub struct ReadBoard<C: Ctx> {
    pub configuration: Configuration<C>,
    /// One per board message, in board order.
    pub summaries: Vec<MessageSummary>,
    /// The messages the reader was asked to keep whole, in board order.
    pub retained: Vec<Message>,
}

/// The configuration the board's first Configuration message carries, if it
/// is trusted, as `configuration_state` decides for a board that has only it.
enum FirstConfiguration<C: Ctx> {
    NotSeen,
    Trusted {
        config: Configuration<C>,
        hash: Vec<u8>,
    },
    Foreign,
}

/// Reads a board page by page, in board order, with the result `verify_board`
/// gives for the whole board and the same error:
///
/// - a row that does not deserialize is reported first, as deserializing the
///   whole board before verifying it did;
/// - then a missing configuration, more than one, or one not trusted;
/// - then the first message, in board order, that fails `verify_message`.
///
/// Each page is deserialized and verified on `pool` as soon as it arrives,
/// against the board's first configuration message (messages before it, if
/// any, wait for it). Every message is verified: a second configuration or
/// an earlier fault only decides the error, and once the outcome is an error
/// the remaining rows are still read for it but not verified. A verified
/// message is then reduced to its `MessageSummary`, and kept whole only if
/// `retain` says so, so the board is never held whole in memory.
pub struct BoardReader<C: Ctx, R: Fn(&Message) -> bool> {
    manager: StrandSignaturePk,
    retain: R,
    decode_error: Option<anyhow::Error>,
    configurations: usize,
    first_configuration: FirstConfiguration<C>,
    /// Messages before the first configuration message.
    waiting: Vec<Message>,
    verify_error: Option<anyhow::Error>,
    summaries: Vec<MessageSummary>,
    retained: Vec<Message>,
}

impl<C: Ctx, R: Fn(&Message) -> bool + Sync> BoardReader<C, R> {
    pub fn new(manager: StrandSignaturePk, retain: R) -> Self {
        BoardReader {
            manager,
            retain,
            decode_error: None,
            configurations: 0,
            first_configuration: FirstConfiguration::NotSeen,
            waiting: Vec::new(),
            verify_error: None,
            summaries: Vec::new(),
            retained: Vec::new(),
        }
    }

    /// Takes the next rows of the board, serialized, in board order.
    pub fn push_page(&mut self, rows: Vec<&[u8]>, pool: &ThreadPool) {
        if self.decode_error.is_some() {
            return;
        }
        let decoded: Vec<_> = pool.install(|| {
            rows.par_iter()
                .map(|row| Message::strand_deserialize(row))
                .collect()
        });
        drop(rows);
        let mut page = Vec::with_capacity(decoded.len());
        for message in decoded {
            match message {
                Ok(message) => page.push(message),
                Err(error) => {
                    self.decode_error = Some(error.into());
                    self.waiting = Vec::new();
                    self.summaries = Vec::new();
                    self.retained = Vec::new();
                    return;
                }
            }
        }
        for message in &page {
            if matches!(message.statement, Statement::Configuration(..)) {
                self.configurations += 1;
                if self.configurations == 1 {
                    self.first_configuration = self.trust(message);
                }
            }
        }
        if matches!(self.first_configuration, FirstConfiguration::NotSeen) {
            self.waiting.extend(page);
            return;
        }
        let mut page_with_waiting = std::mem::take(&mut self.waiting);
        page_with_waiting.extend(page);
        self.verify_and_keep(page_with_waiting, pool);
    }

    fn trust(&self, message: &Message) -> FirstConfiguration<C> {
        let config = message
            .artifact
            .as_ref()
            .and_then(|bytes| Configuration::<C>::strand_deserialize(bytes).ok());
        match config {
            Some(config)
                if config.is_valid()
                    && config.protocol_manager == self.manager
                    && message.verify(&config).is_ok() =>
            {
                match config
                    .strand_serialize()
                    .ok()
                    .and_then(|bytes| strand::hash::hash(&bytes).ok())
                {
                    Some(hash) => FirstConfiguration::Trusted { config, hash },
                    None => FirstConfiguration::Foreign,
                }
            }
            _ => FirstConfiguration::Foreign,
        }
    }

    fn verify_and_keep(&mut self, page: Vec<Message>, pool: &ThreadPool) {
        if self.verify_error.is_none() && self.configurations == 1 {
            if let FirstConfiguration::Trusted { config, hash } = &self.first_configuration {
                let first_error = pool.install(|| {
                    page.par_iter()
                        .map(|message| verify_message_with(message, config, hash))
                        .find_first(|verified| verified.is_err())
                });
                if let Some(Err(error)) = first_error {
                    self.verify_error = Some(error);
                }
            }
        }
        self.summaries.reserve(page.len());
        for message in page {
            self.summaries.push(MessageSummary::from(&message));
            if (self.retain)(&message) {
                self.retained.push(message);
            }
        }
    }

    /// The verified board, or the error `verify_board` gives for it.
    pub fn finish(self) -> Result<ReadBoard<C>> {
        if let Some(error) = self.decode_error {
            return Err(error);
        }
        if self.configurations == 0 {
            return Err(anyhow!("Board configuration is missing"));
        }
        let FirstConfiguration::Trusted { config, .. } = self.first_configuration else {
            return Err(anyhow!(
                "Board configuration does not match the trusted manager"
            ));
        };
        if self.configurations != 1 {
            return Err(anyhow!(
                "Board configuration does not match the trusted manager"
            ));
        }
        if let Some(error) = self.verify_error {
            return Err(error);
        }
        Ok(ReadBoard {
            configuration: config,
            summaries: self.summaries,
            retained: self.retained,
        })
    }
}

fn same_public_key(left: &Statement, right: &Statement) -> bool {
    match (left, right) {
        (
            Statement::PublicKey(_, c, p, s, h),
            Statement::PublicKey(_, c2, p2, s2, h2) | Statement::PublicKeySigned(_, c2, p2, s2, h2),
        ) => (c, p, s, h) == (c2, p2, s2, h2),
        _ => false,
    }
}

/// Require the producing trustee and every other trustee to agree on the complete key statement.
pub fn agreed_public_key<'a, C: Ctx>(
    messages: &'a [Message],
    config: &Configuration<C>,
) -> Option<&'a Message> {
    messages.iter().find(|candidate| {
        matches!(candidate.statement, Statement::PublicKey(..))
            && candidate.artifact.is_some()
            && config.trustees.first() == Some(&candidate.sender.pk)
            && config.trustees.iter().all(|pk| {
                messages.iter().any(|m| {
                    &m.sender.pk == pk && same_public_key(&candidate.statement, &m.statement)
                })
            })
    })
}

fn same_plaintexts(left: &Statement, right: &Statement) -> bool {
    match (left, right) {
        (
            Statement::Plaintexts(_, c, b, p, d, h, k),
            Statement::Plaintexts(_, c2, b2, p2, d2, h2, k2)
            | Statement::PlaintextsSigned(_, c2, b2, p2, d2, h2, k2),
        ) => (c, b, p, d, h, k) == (c2, b2, p2, d2, h2, k2),
        _ => false,
    }
}

/// The results on the board that are ready: every selected decryption trustee
/// agrees with its producer. Only a batch's own messages can decide that, so
/// they're grouped once instead of scanning the board for each candidate.
pub fn agreed_plaintexts<'a, C: Ctx>(
    messages: &'a [Message],
    config: &Configuration<C>,
) -> Vec<&'a Message> {
    let mut batches: HashMap<BatchNumber, Vec<&Message>> = HashMap::new();
    for message in messages {
        if matches!(
            message.statement,
            Statement::Ballots(..) | Statement::Plaintexts(..) | Statement::PlaintextsSigned(..)
        ) {
            batches
                .entry(message.statement.get_batch_number())
                .or_default()
                .push(message);
        }
    }
    messages
        .iter()
        .filter(|candidate| {
            batches
                .get(&candidate.statement.get_batch_number())
                .is_some_and(|batch| plaintexts_agreed(candidate, batch, config))
        })
        .collect()
}

fn plaintexts_agreed<C: Ctx>(
    candidate: &Message,
    messages: &[&Message],
    config: &Configuration<C>,
) -> bool {
    let Statement::Plaintexts(_, cfg, batch, _, _, _, pk) = &candidate.statement else {
        return false;
    };
    if candidate.artifact.is_none() {
        return false;
    }
    messages.iter().any(|ballots| {
        let Statement::Ballots(_, bc, bb, _, bk, selected) = &ballots.statement else {
            return false;
        };
        if (cfg, batch, pk) != (bc, bb, bk) || config.threshold > selected.len() {
            return false;
        }
        let active = &selected[..config.threshold];
        if selected[config.threshold..]
            .iter()
            .any(|p| *p != NULL_TRUSTEE)
            || active
                .iter()
                .enumerate()
                .any(|(i, p)| *p == 0 || *p > config.trustees.len() || active[..i].contains(p))
        {
            return false;
        }
        config.trustees.get(active[0] - 1) == Some(&candidate.sender.pk)
            && active.iter().all(|position| {
                messages.iter().any(|m| {
                    m.sender.pk == config.trustees[*position - 1]
                        && same_plaintexts(&candidate.statement, &m.statement)
                })
            })
    })
}
