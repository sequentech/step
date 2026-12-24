// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A signed board with the message mix of a tally: the keys ceremony, then
//! for each batch its ballots, a mix and a mix signature per selected trustee,
//! a decryption factors message per selected trustee and the results with
//! their signature. Artifacts are random bytes of a chosen size: verification
//! only hashes them, so their content does not change its cost.

use super::*;
use crate::messages::{message::Signer, protocol_manager::ProtocolManager};
use std::marker::PhantomData;
use strand::{
    backend::ristretto::RistrettoCtx, serialization::StrandSerialize, signature::StrandSignatureSk,
};

pub(crate) type Manager = ProtocolManager<RistrettoCtx>;

/// Artifact sizes in bytes, by kind.
#[derive(Clone, Copy)]
pub(crate) struct ArtifactSizes {
    pub ballots: usize,
    pub mix: usize,
    pub decryption_factors: usize,
    pub plaintexts: usize,
}

impl ArtifactSizes {
    /// Batches with no or very few ballots, as in an event with many more
    /// areas than votes.
    pub const EMPTY_BATCHES: ArtifactSizes = ArtifactSizes {
        ballots: 16,
        mix: 400,
        decryption_factors: 100,
        plaintexts: 16,
    };
    /// Batches of about a hundred ballots.
    pub const HUNDRED_BALLOTS: ArtifactSizes = ArtifactSizes {
        ballots: 6_400,
        mix: 40_000,
        decryption_factors: 10_000,
        plaintexts: 3_200,
    };
}

pub(crate) struct SyntheticBoard {
    pub manager: Manager,
    pub cfg: Configuration<RistrettoCtx>,
    pub messages: Vec<Message>,
}

fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + seed * 7) as u8).collect()
}

fn hash(bytes: &[u8]) -> [u8; 64] {
    strand::hash::hash_to_array(bytes).unwrap()
}

/// A board of `batches` batches, decrypted by the first two of three trustees.
pub(crate) fn synthetic_board(batches: usize, sizes: ArtifactSizes) -> SyntheticBoard {
    let manager = Manager::new(StrandSignatureSk::gen().unwrap());
    let trustees: Vec<Manager> = (0..3)
        .map(|_| Manager::new(StrandSignatureSk::gen().unwrap()))
        .collect();
    let cfg = Configuration::<RistrettoCtx>::new(
        1,
        StrandSignaturePk::from_sk(&manager.signing_key).unwrap(),
        trustees
            .iter()
            .map(|t| StrandSignaturePk::from_sk(&t.signing_key).unwrap())
            .collect(),
        2,
        PhantomData,
    );
    let cfg_h = ConfigurationHash::from_configuration(&cfg).unwrap();
    let mut messages = vec![Message::bootstrap_msg(&cfg, &manager).unwrap()];

    // Keys ceremony.
    for (i, trustee) in trustees.iter().enumerate() {
        messages.push(Message::configuration_msg(&cfg, trustee).unwrap());
        let channel = bytes(200, i);
        messages.push(
            trustee
                .sign(
                    Statement::channel_stmt(cfg_h, ChannelHash(hash(&channel))),
                    Some(channel),
                )
                .unwrap(),
        );
    }
    for (i, trustee) in trustees.iter().enumerate() {
        let shares = bytes(300, 10 + i);
        messages.push(
            trustee
                .sign(
                    Statement::shares_stmt(cfg_h, SharesHash(hash(&shares))),
                    Some(shares),
                )
                .unwrap(),
        );
    }
    let public_key = bytes(64, 99);
    let pk_h = PublicKeyHash(hash(&public_key));
    let shares_hs = SharesHashes([[1; 64]; MAX_TRUSTEES]);
    let channels_hs = ChannelsHashes([[2; 64]; MAX_TRUSTEES]);
    for (i, trustee) in trustees.iter().enumerate() {
        let (statement, artifact) = if i == 0 {
            (
                Statement::pk_stmt(cfg_h, pk_h, shares_hs, channels_hs),
                Some(public_key.clone()),
            )
        } else {
            (
                Statement::pk_signed_stmt(cfg_h, pk_h, shares_hs, channels_hs),
                None,
            )
        };
        messages.push(trustee.sign(statement, artifact).unwrap());
    }

    // Tally batches.
    let mut selected = [NULL_TRUSTEE; MAX_TRUSTEES];
    selected[0] = 1;
    selected[1] = 2;
    let active = &trustees[..2];
    for batch in 0..batches {
        let ballots = bytes(sizes.ballots, batch);
        let ballots_h = CiphertextsHash(hash(&ballots));
        messages.push(
            manager
                .sign(
                    Statement::ballots_stmt(cfg_h, ballots_h, pk_h, batch, selected),
                    Some(ballots),
                )
                .unwrap(),
        );
        let mut source = ballots_h;
        for (mix_number, mixer) in active.iter().enumerate() {
            let mix = bytes(sizes.mix, batch + mix_number);
            let mix_h = CiphertextsHash(hash(&mix));
            messages.push(
                mixer
                    .sign(
                        Statement::mix_stmt(cfg_h, source, mix_h, batch, mix_number),
                        Some(mix),
                    )
                    .unwrap(),
            );
            for signer in active.iter().filter(|t| !std::ptr::eq(*t, mixer)) {
                messages.push(
                    signer
                        .sign(
                            Statement::mix_signed_stmt(cfg_h, source, mix_h, batch, mix_number),
                            None,
                        )
                        .unwrap(),
                );
            }
            source = mix_h;
        }
        let mut dfactors_hs = [[0u8; 64]; MAX_TRUSTEES];
        for (i, trustee) in active.iter().enumerate() {
            let factors = bytes(sizes.decryption_factors, batch + 100 + i);
            dfactors_hs[i] = hash(&factors);
            messages.push(
                trustee
                    .sign(
                        Statement::decryption_factors_stmt(
                            cfg_h,
                            batch,
                            DecryptionFactorsHash(dfactors_hs[i]),
                            source,
                            shares_hs,
                        ),
                        Some(factors),
                    )
                    .unwrap(),
            );
        }
        let plaintexts = bytes(sizes.plaintexts, batch + 200);
        let plaintexts_h = PlaintextsHash(hash(&plaintexts));
        let dfactors_hs = DecryptionFactorsHashes(dfactors_hs);
        messages.push(
            active[0]
                .sign(
                    Statement::plaintexts_stmt(
                        cfg_h,
                        batch,
                        plaintexts_h,
                        dfactors_hs,
                        source,
                        pk_h,
                    ),
                    Some(plaintexts),
                )
                .unwrap(),
        );
        messages.push(
            active[1]
                .sign(
                    Statement::plaintexts_signed_stmt(
                        cfg_h,
                        batch,
                        plaintexts_h,
                        dfactors_hs,
                        source,
                        pk_h,
                    ),
                    None,
                )
                .unwrap(),
        );
    }
    SyntheticBoard {
        manager,
        cfg,
        messages,
    }
}

/// The board's rows as the database stores them.
pub(crate) fn serialized(messages: &[Message]) -> Vec<Vec<u8>> {
    messages
        .iter()
        .map(|message| message.strand_serialize().unwrap())
        .collect()
}
