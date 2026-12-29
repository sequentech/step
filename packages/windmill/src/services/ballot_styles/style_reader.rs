// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reads stored ballot styles by id, a page at a time and in the order asked
//! for, so a check over a publication with many areas holds one page of them.
//!
//! The ids come from one statement
//! ([`crate::postgres::ballot_style::get_publication_style_index`]) and the
//! `ballot_eml` of a generated publication can't change (the database refuses
//! it), so the pages show the same publication one large read would.

use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::ballot::BallotStyle;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use std::collections::HashMap;
use uuid::Uuid;

use crate::postgres::ballot_style::get_ballot_emls_by_id;

/// Ballot styles read together.
pub(crate) const STYLE_PAGE_SIZE: usize = 64;

/// Ballot styles that can be read again by id.
pub(crate) trait StyleSource {
    /// Calls `visit` with each of these styles, in this order.
    async fn read(
        &self,
        ids: &[Uuid],
        visit: &mut (dyn FnMut(Uuid, &BallotStyle) -> Result<()> + Send),
    ) -> Result<()>;
}

/// The stored ballot styles of an event.
#[derive(Clone, Copy)]
pub(crate) struct StyleReader<'a> {
    pub transaction: &'a Transaction<'a>,
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
}

impl StyleReader<'_> {
    /// Calls `visit` with the stored `ballot_eml` of each of these styles, in
    /// this order. A style that is gone or has none is an error: the caller
    /// listed it as one that has it.
    pub async fn read_emls(
        &self,
        ids: &[Uuid],
        visit: &mut (dyn FnMut(Uuid, &str) -> Result<()> + Send),
    ) -> Result<()> {
        for page in ids.chunks(STYLE_PAGE_SIZE) {
            let emls: HashMap<Uuid, Option<String>> = get_ballot_emls_by_id(
                self.transaction,
                self.tenant_id,
                self.election_event_id,
                page,
            )
            .await?
            .into_iter()
            .collect();
            for id in page {
                let eml = emls
                    .get(id)
                    .and_then(Option::as_deref)
                    .with_context(|| format!("Ballot style {id} changed while it was read"))?;
                visit(*id, eml)?;
            }
        }
        Ok(())
    }
}

impl StyleSource for StyleReader<'_> {
    async fn read(
        &self,
        ids: &[Uuid],
        visit: &mut (dyn FnMut(Uuid, &BallotStyle) -> Result<()> + Send),
    ) -> Result<()> {
        self.read_emls(ids, &mut |id, eml| {
            let style = deserialize_str::<BallotStyle>(eml).map_err(|error| anyhow!("{error}"))?;
            visit(id, &style)
        })
        .await
    }
}
