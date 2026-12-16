// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::utils::keycloak::get_keyckloak_pool;
use crate::utils::read_config::load_external_config;
use anyhow::Result;
use clap::Args;
use colored::Colorize;
use serde_json::Value;
use std::env;
use tokio_postgres::Transaction;
use uuid::Uuid;
use windmill::services::providers::transactions_provider::provide_hasura_transaction;

#[derive(Args)]
#[command(about)]
pub struct DuplicateVotes {
    /// Working directory for input/output
    #[arg(long)]
    working_directory: String,

    #[arg(long)]
    num_votes: usize,

    /// Ballot to copy, instead of `duplicate_votes.row_id_to_clone` in the config.
    #[arg(long)]
    ballot_id: Option<String>,

    /// Only voters whose username starts with this prefix.
    #[arg(long)]
    username_prefix: Option<String>,

    /// Voters to skip, in username order, before the first one that gets a copy.
    #[arg(long, default_value_t = 0)]
    offset: usize,
}

/// The realm's voters whose username starts with a prefix, in a fixed order.
const VOTERS_QUERY: &str = "\
    SELECT ue.id FROM user_entity AS ue \
    JOIN realm AS r ON ue.realm_id = r.id \
    WHERE r.name = $1 AND ue.username LIKE $2 \
    ORDER BY ue.username COLLATE \"C\" LIMIT $3 OFFSET $4";

/// `text` with LIKE's wildcards escaped.
fn like_literal(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The LIKE pattern of the voters whose username starts with `prefix`, or of every voter.
fn voter_pattern(prefix: Option<&str>) -> String {
    format!("{}%", like_literal(prefix.unwrap_or_default()))
}

/// The LIMIT and OFFSET of `count` voters after the first `offset`, as Postgres bigints.
fn voter_page(count: usize, offset: usize) -> anyhow::Result<(i64, i64)> {
    Ok((i64::try_from(count)?, i64::try_from(offset)?))
}

/// The ballot to copy: `--ballot-id`, else the configured row.
fn source_ballot_id(ballot_id: Option<&str>, configured: String) -> String {
    ballot_id.map_or(configured, str::to_string)
}

impl DuplicateVotes {
    /// Execute the rendering process
    pub fn run(&self) {
        let runtime = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
        match runtime.block_on(self.run_duplicate_votes(&self.working_directory, self.num_votes)) {
            Ok(_) => println!("{}", "Successfully duplicate vote".green()),
            Err(err) => {
                eprintln!("Error! Failed to duplicate vote: {err:?}");
                std::process::exit(1);
            }
        }
    }

    pub async fn run_duplicate_votes(
        &self,
        working_dir: &str,
        num_votes: usize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let config = load_external_config(working_dir)?;
        let realm_name = config.realm_name;

        let duplicate_votes_config = config.duplicate_votes;
        let row_id_to_clone = source_ballot_id(
            self.ballot_id.as_deref(),
            duplicate_votes_config.row_id_to_clone,
        );

        let kc_client = get_keyckloak_pool()
            .await?
            .get()
            .await
            .map_err(|e| anyhow::anyhow!("Error getting hasura client: {}", e.to_string()))?;

        let prefix = voter_pattern(self.username_prefix.as_deref());
        let (limit, offset) = voter_page(num_votes, self.offset)?;
        let kc_rows = kc_client
            .query(VOTERS_QUERY, &[&realm_name, &prefix, &limit, &offset])
            .await?;
        let existing_user_ids: Vec<String> = kc_rows
            .iter()
            .filter_map(|row| row.get::<_, Option<String>>(0))
            .collect();
        println!("Number of existing user IDs::: {}", existing_user_ids.len());

        provide_hasura_transaction(|hasura_transaction| {
            let existing_user_ids = existing_user_ids.clone();
            let row_id_to_clone = row_id_to_clone.clone();

            Box::pin(async move {
                insert_votes(hasura_transaction, existing_user_ids, row_id_to_clone).await
            })
        })
        .await?;

        println!("Inserted {} duplicate votes.", &existing_user_ids.len());
        Ok(())
    }
}

async fn insert_votes(
    hasura_transaction: &Transaction<'_>,
    existing_user_ids: Vec<String>,
    row_id_to_clone: String,
) -> Result<()> {
    let base_query = "\
    SELECT tenant_id, election_event_id, election_id, area_id, annotations, content, cast_ballot_signature, ballot_id \
        FROM sequent_backend.cast_vote WHERE id = $1";
    let base_row = hasura_transaction
        .query_opt(base_query, &[&Uuid::parse_str(&row_id_to_clone)?])
        .await?;
    let Some(row) = base_row else {
        return Err(anyhow::anyhow!("No ballot {row_id_to_clone} to clone"));
    };
    let tenant_id = row.try_get::<_, Uuid>(0)?;
    let election_event_id = row.try_get::<_, Uuid>(1)?;
    let election_id = row.try_get::<_, Uuid>(2)?;
    let area_id = row.try_get::<_, Uuid>(3)?;
    let annotations: Value = row.get(4);
    let content: String = row.get::<_, &str>(5).to_string();
    let cast_ballot_signature: Vec<u8> = row.get(6);
    let ballot_id: String = row.get::<_, &str>(7).to_string();

    let batch_size = env::var("DEFAULT_SQL_BATCH_SIZE")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1000);

    let row_param_count = 9; // Each row has 9 parameters.

    for batch in existing_user_ids.chunks(batch_size) {
        let total_params = batch.len() * row_param_count;

        // Preallocate for efficiency
        let mut query = String::with_capacity(100 + total_params * 3);
        query.push_str("INSERT INTO sequent_backend.cast_vote (voter_id_string, election_id, tenant_id, area_id, annotations, content, cast_ballot_signature, election_event_id, ballot_id) VALUES ");

        let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
            Vec::with_capacity(total_params);

        let mut placeholders = Vec::with_capacity(batch.len());

        for (i, uid) in batch.iter().enumerate() {
            let start = i * row_param_count + 1;
            let placeholder = (start..start + row_param_count)
                .map(|idx| format!("${}", idx))
                .collect::<Vec<_>>()
                .join(", ");

            placeholders.push(format!("({})", placeholder));

            // Push parameters
            params.push(uid);
            params.push(&election_id);
            params.push(&tenant_id);
            params.push(&area_id);
            params.push(&annotations);
            params.push(&content);
            params.push(&cast_ballot_signature);
            params.push(&election_event_id);
            params.push(&ballot_id);
        }

        query.push_str(&placeholders.join(", "));

        hasura_transaction.execute(query.as_str(), &params).await?;
    }

    Ok(())
}

#[cfg(test)]
mod voter_selection_tests {
    use super::{like_literal, source_ballot_id, voter_page, voter_pattern, VOTERS_QUERY};

    #[test]
    fn a_username_prefix_matches_only_itself() {
        assert_eq!(like_literal("e2e-ab12-c"), "e2e-ab12-c");
        assert_eq!(like_literal("e2e_1%"), "e2e\\_1\\%");
        assert_eq!(like_literal("a\\b"), "a\\\\b");
    }

    #[test]
    fn without_a_prefix_every_voter_matches() {
        assert_eq!(voter_pattern(None), "%");
        assert_eq!(voter_pattern(Some("e2e_a")), "e2e\\_a%");
    }

    #[test]
    fn pages_that_postgres_cannot_hold_are_refused() {
        assert_eq!(voter_page(10_000, 30).expect("fits"), (10_000, 30));
        assert!(voter_page(usize::MAX, 0).is_err());
        assert!(voter_page(1, usize::MAX).is_err());
    }

    #[test]
    fn the_ballot_argument_wins_over_the_configured_row() {
        let configured = "configured-row".to_string();
        assert_eq!(source_ballot_id(Some("given"), configured.clone()), "given");
        assert_eq!(source_ballot_id(None, configured), "configured-row");
    }

    #[test]
    fn voters_come_in_byte_order_so_offsets_select_disjoint_slices() {
        assert!(VOTERS_QUERY.contains("ORDER BY ue.username COLLATE \"C\""));
        assert!(VOTERS_QUERY.contains("LIMIT $3 OFFSET $4"));
    }
}
