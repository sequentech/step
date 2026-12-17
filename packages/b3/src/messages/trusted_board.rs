// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use rayon::{prelude::*, ThreadPool};
use std::collections::HashMap;
use strand::{context::Ctx, serialization::StrandDeserialize, signature::StrandSignaturePk};

use super::{artifact::Configuration, message::Message, newtypes::*, statement::Statement};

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
    let verified = message.verify(config)?;
    if !matches!(
        message.statement,
        Statement::Configuration(..) | Statement::Ballots(..)
    ) && verified.signer_position == PROTOCOL_MANAGER_INDEX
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
    let first_error = pool.install(|| {
        messages
            .par_iter()
            .map(|message| verify_message(message, &config))
            .find_first(|verified| verified.is_err())
    });
    if let Some(error) = first_error {
        error?;
    }
    Ok(config)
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
