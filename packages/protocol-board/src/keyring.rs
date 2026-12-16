// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The identities a trustee's sessions take part with, and how long each is
//! kept.
//!
//! A trustee that keeps its keys file has one permanent identity. A trustee
//! whose keys are sealed to the HSM keeps each fresh identity it generates
//! until that identity is dropped, and holds keys opened for a tally for that
//! tally's board, until a deadline it is given. An identity is named by both
//! of its public keys.

use std::collections::BTreeMap;

use anyhow::{ensure, Result};
use wbraid::messages::artifact::Configuration;

use crate::{BoardName, Ctx, TrusteePublicKeys, TrusteeSecrets};

#[cfg(test)]
mod tests;

/// An identity the ring keeps besides the permanent one.
struct Kept {
    secrets: TrusteeSecrets,
    share_encryption_public_key: String,
    /// Kept until [`KeyRing::drop_fresh`], whatever its holds.
    fresh: bool,
    /// The boards it is held for, each until a deadline in seconds since the
    /// Unix epoch.
    holds: BTreeMap<BoardName, u64>,
}

/// The identities of one trustee's sessions. The default ring has none.
#[derive(Default)]
pub struct KeyRing {
    /// The keys file's identity, kept for as long as the process runs.
    permanent: Option<TrusteeSecrets>,
    /// The other identities, by signing public key.
    kept: BTreeMap<String, Kept>,
    /// Changes whenever the identities or their holds do.
    generation: u64,
}

impl KeyRing {
    /// The ring of a trustee that keeps its keys file: that one identity, for
    /// as long as the process runs.
    pub fn permanent(secrets: TrusteeSecrets) -> KeyRing {
        KeyRing {
            permanent: Some(secrets),
            kept: BTreeMap::new(),
            generation: 0,
        }
    }

    /// Whether the ring has a keys file's identity.
    pub fn has_permanent(&self) -> bool {
        self.permanent.is_some()
    }

    /// A number that changes whenever the ring's identities or their holds
    /// change, and only then: what waits for keys is tried again when it
    /// does.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The identity `configuration` lists among its trustees, if the ring has
    /// it.
    pub fn listed_in(
        &self,
        configuration: &Configuration<Ctx>,
    ) -> Option<&TrusteeSecrets> {
        self.permanent
            .iter()
            .chain(self.kept.values().map(|kept| &kept.secrets))
            .find(|secrets| secrets.is_listed_in(configuration))
    }

    /// The identity with both of these public keys, if the ring has it.
    pub fn by_public_keys(
        &self,
        keys: &TrusteePublicKeys,
    ) -> Option<&TrusteeSecrets> {
        let kept = self.kept_by(keys).map(|kept| &kept.secrets);
        kept.or_else(|| {
            self.permanent.as_ref().filter(|secrets| {
                secrets.public_keys().is_ok_and(|own| own == *keys)
            })
        })
    }

    /// Keep `secrets`, generated in this process, until
    /// [`KeyRing::drop_fresh`].
    pub fn add_fresh(&mut self, secrets: TrusteeSecrets) -> Result<()> {
        let keys = secrets.public_keys()?;
        let kept = self.entry(secrets, keys)?;
        if !kept.fresh {
            kept.fresh = true;
            self.changed();
        }
        Ok(())
    }

    /// Stop keeping the fresh identity with both of these public keys. It
    /// stays while it is held for a board. Whether the ring had it as fresh.
    pub fn drop_fresh(&mut self, keys: &TrusteePublicKeys) -> bool {
        let Some(kept) = self.kept.get_mut(&keys.signing_public_key) else {
            return false;
        };
        if !kept.fresh
            || kept.share_encryption_public_key
                != keys.share_encryption_public_key
        {
            return false;
        }
        kept.fresh = false;
        self.prune();
        self.changed();
        true
    }

    /// Hold `secrets` for `board` until `until`, in seconds since the Unix
    /// epoch. A board is held by one identity: an earlier hold of it ends.
    pub fn hold(
        &mut self,
        secrets: TrusteeSecrets,
        board: BoardName,
        until: u64,
    ) -> Result<()> {
        let keys = secrets.public_keys()?;
        let held = self
            .kept_by(&keys)
            .and_then(|kept| kept.holds.get(&board))
            .copied();
        if held == Some(until) {
            return Ok(());
        }
        self.release(&board);
        self.entry(secrets, keys)?.holds.insert(board, until);
        self.changed();
        Ok(())
    }

    /// Whether an identity is held for `board`.
    pub fn holds(&self, board: &BoardName) -> bool {
        self.kept
            .values()
            .any(|kept| kept.holds.contains_key(board))
    }

    /// End the hold of `board`. An identity that is neither fresh nor held
    /// for another board leaves the ring.
    pub fn release(&mut self, board: &BoardName) {
        let mut released = false;
        for kept in self.kept.values_mut() {
            released |= kept.holds.remove(board).is_some();
        }
        if released {
            self.prune();
            self.changed();
        }
    }

    /// End every hold whose deadline is `now` or earlier, and return the
    /// boards they held, in order.
    pub fn drop_expired(&mut self, now: u64) -> Vec<BoardName> {
        let mut expired = Vec::new();
        for kept in self.kept.values_mut() {
            kept.holds.retain(|board, until| {
                let held = *until > now;
                if !held {
                    expired.push(board.clone());
                }
                held
            });
        }
        if !expired.is_empty() {
            self.prune();
            self.changed();
        }
        expired.sort();
        expired
    }

    /// The identity kept besides the permanent one with both of these public
    /// keys.
    fn kept_by(&self, keys: &TrusteePublicKeys) -> Option<&Kept> {
        self.kept.get(&keys.signing_public_key).filter(|kept| {
            kept.share_encryption_public_key == keys.share_encryption_public_key
        })
    }

    /// The ring's entry for `secrets`, whose public keys are `keys`, added if
    /// the ring doesn't have it.
    fn entry(
        &mut self,
        secrets: TrusteeSecrets,
        keys: TrusteePublicKeys,
    ) -> Result<&mut Kept> {
        let TrusteePublicKeys {
            signing_public_key,
            share_encryption_public_key,
        } = keys;
        let kept =
            self.kept.entry(signing_public_key).or_insert_with(|| Kept {
                secrets,
                share_encryption_public_key: share_encryption_public_key
                    .clone(),
                fresh: false,
                holds: BTreeMap::new(),
            });
        ensure!(
            kept.share_encryption_public_key == share_encryption_public_key,
            "the ring already has another identity with this signing key"
        );
        Ok(kept)
    }

    /// Let go of the identities that are neither fresh nor held.
    fn prune(&mut self) {
        self.kept
            .retain(|_, kept| kept.fresh || !kept.holds.is_empty());
    }

    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}
