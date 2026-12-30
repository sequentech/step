// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
// use crate::hasura::trustee::get_trustees_by_name;
use crate::postgres::cast_vote::count_unresolved_cast_votes;
use crate::postgres::election::get_elections;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::trustee::get_trustees_by_name;
use crate::services::cast_votes::{find_area_ballots, CastVote};
use crate::services::celery_app::get_worker_threads;
use crate::services::ceremonies::auditable_ballots::{
    remove_auditable_upload, save_auditable_ballots, write_ballot,
};
use crate::services::cpu_bound::spawn_cpu_bound;
use crate::services::database::{get_hasura_pool, get_keycloak_pool, PgConfig};
use crate::services::election::get_election_event_elections;
use crate::services::join::merge_join_csv;
use crate::services::join::MultiplicitySource;
use crate::services::protocol_manager::*;
use crate::services::public_keys::deserialize_public_key;
use crate::services::reusable_clients::ReusableClients;
use crate::services::users::{
    list_keycloak_enabled_users_by_area_id_and_authorized_elections, VoterMultiplicityColumn,
};
use crate::services::weight_batches::{reconcile_batch, weight_batch_offsets, BatchReconciliation};
use anyhow::{anyhow, Context, Result};
use b3::client::pgsql::PgsqlB3Client;
use b3::messages::artifact::{Ballots, Configuration};
use b3::messages::message::Message;
use b3::messages::newtypes::BatchNumber;
use b3::messages::newtypes::TrusteeSet;
use b3::messages::statement::StatementType;
use base64::{
    alphabet,
    engine::{self, general_purpose},
    Engine as _,
};
use chrono::{DateTime, Utc};
use csv::WriterBuilder;
use deadpool_postgres::Transaction;
use futures::StreamExt;
use sequent_core::ballot::{
    ContestEncryptionPolicy, DelegatedVotingPolicy, ElectionPresentation, HashableBallot,
    WeightedVotingPolicy,
};
use sequent_core::multi_ballot::HashableMultiBallot;
use sequent_core::serialization::base64::{Base64Deserialize, Base64Serialize};
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::date::ISO8601;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::{TallySessionContest, TallySessionContestAnnotations};
use sequent_core::types::keycloak::MIN_WEIGHT_BATCH_ANONYMITY;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use strand::backend::ristretto::RistrettoCtx;
use strand::elgamal::Ciphertext;
use strand::serialization::StrandDeserialize;
use strand::signature::StrandSignaturePk;
use tempfile::NamedTempFile;
use tokio::task::JoinHandle;
use tracing::{event, instrument, Level};

use deadpool_postgres::Client as DbClient;

use std::sync::Arc; // Add this import

#[instrument(skip_all, err)]
pub async fn insert_ballots_messages(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board_name: &str,
    trustee_names: Vec<String>,
    board_messages: Arc<Vec<Message>>,
    configuration: &Configuration<RistrettoCtx>,
    tally_session_contests: Vec<TallySessionContest>,
    contest_encryption_policy: ContestEncryptionPolicy,
    delegated_voting_policy: DelegatedVotingPolicy,
    weighted_voting_policy: WeightedVotingPolicy,
    weight_batches: u32,
) -> Result<Vec<TallySessionContest>> {
    // A delegate's ballot has no defined weighted semantics, so refuse rather
    // than silently computing weight * (1 + delegate_count). This is a backstop:
    // `create_tally_ceremony` rejects the same combination when the session is
    // created, which is where an operator can still act on it.
    let is_voter_weighted = weighted_voting_policy == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING;
    if is_voter_weighted && delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
        return Err(anyhow!(
            "Delegated voting and voter-weighted voting cannot both be enabled \
             on the same election event"
        ));
    }
    let trustees = get_trustees_by_name(hasura_transaction, &tenant_id, &trustee_names).await?;

    event!(Level::INFO, "trustees len: {:?}", trustees.len());

    // get trustees keys from input strings
    let deserialized_trustee_pks: Vec<StrandSignaturePk> = trustees
        .clone()
        .into_iter()
        .map(|trustee| {
            let public_key = trustee
                .public_key
                .ok_or(anyhow!("Missing trustee public key"))?;
            deserialize_public_key(public_key)
        })
        .collect::<Result<Vec<_>>>()?;

    event!(
        Level::INFO,
        "deserialized_trustee_pks len: {:?}",
        deserialized_trustee_pks.len()
    );

    let realm = get_event_realm(&tenant_id, &election_event_id);
    // Wrap protocol_manager in an Arc
    let protocol_manager = Arc::new(
        get_protocol_manager(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            board_name,
        )
        .await?,
    );
    // The board as the caller read and verified it in this same run, under the
    // tally lock: only this dump posts Ballots messages, so no batch can have
    // appeared since. Reading and verifying it again here took as long as the
    // first time, minutes on a large board.
    let configuration = configuration.clone();
    let (public_key_hash, posted_ballots) = {
        let board_messages = Arc::clone(&board_messages);
        let configuration = configuration.clone();
        spawn_cpu_bound(move || -> Result<_> {
            let public_key_hash =
                get_public_key_hash::<RistrettoCtx>(&board_messages, &configuration)?;
            Ok((public_key_hash, posted_ballots_by_batch(&board_messages)))
        })
        .await??
    };
    let posted_ballots_batches: Arc<HashSet<BatchNumber>> =
        Arc::new(posted_ballots.keys().copied().collect());
    let posted_ballots = Arc::new(posted_ballots);
    let selected_trustees: TrusteeSet =
        generate_trustee_set(&configuration, deserialized_trustee_pks.clone());

    let election_ids_alias: HashMap<String, String> =
        get_election_event_elections(&hasura_transaction, tenant_id, election_event_id)
            .await?
            .into_iter()
            .filter_map(|election| election.external_id.map(|x| (election.id.clone(), x)))
            .collect();

    // Board connections shared by the contest areas, at most one per area in
    // flight, instead of a new connection per area.
    let board_clients: Arc<ReusableClients<PgsqlB3Client>> = Arc::new(ReusableClients::default());

    // Up to get_worker_threads() contest areas run at once, as before, but
    // the next one starts as soon as one finishes rather than once the whole
    // group has finished. Results keep the order of `tally_session_contests`.
    let tasks = tally_session_contests
        .into_iter()
        .map(|tally_session_contest| {
            // Clone necessary variables for each task. Arc::clone increments the ref count.
            let tenant_id_clone = tenant_id.to_string();
            let election_event_id_clone = election_event_id.to_string();
            let board_name_clone = board_name.to_string();
            let protocol_manager_arc_clone = Arc::clone(&protocol_manager); // Clone the Arc
            let configuration_clone = configuration.clone(); // Assuming Configuration can be cloned
            let public_key_hash_clone = public_key_hash.clone(); // Assuming PublicKeyHash can be cloned
            let selected_trustees_clone = selected_trustees.clone();
            let election_ids_alias_clone = election_ids_alias.clone();
            let contest_encryption_policy_clone = contest_encryption_policy.clone();
            let realm_clone = realm.clone();
            let board_messages_clone = Arc::clone(&board_messages); // board_messages also needs to be cloned if it's not Sync + Send
            let posted_ballots_clone = Arc::clone(&posted_ballots);
            let posted_ballots_batches_clone = Arc::clone(&posted_ballots_batches);
            let board_clients_clone = Arc::clone(&board_clients);
            let multiplicity_column = if delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
                VoterMultiplicityColumn::DelegateCount
            } else if is_voter_weighted {
                VoterMultiplicityColumn::VoteWeight
            } else {
                VoterMultiplicityColumn::None
            };

            tokio::task::spawn_blocking(move || {
                tokio::runtime::Handle::current().block_on(async move {
                    event!(
                Level::INFO,
                "Inserting Ballots message for election {}, contest {}, area {} and batch num {}",
                tally_session_contest.election_id,
                tally_session_contest.contest_id.clone().unwrap_or_default(),
                tally_session_contest.area_id,
                tally_session_contest.session_id,
            );

                    let mut keycloak_db_client: DbClient = get_keycloak_pool()
                        .await
                        .get()
                        .await
                        .with_context(|| "Error acquiring keycloak connection pool")?;
                    let keycloak_transaction_clone = keycloak_db_client
                        .transaction()
                        .await
                        .with_context(|| "Error acquiring keycloak transaction")?;
                    let mut hasura_db_client: DbClient = get_hasura_pool()
                        .await
                        .get()
                        .await
                        .with_context(|| "Error acquiring hasura connection pool")?;
                    let hasura_transaction_clone = hasura_db_client
                        .transaction()
                        .await
                        .with_context(|| "Error acquiring hasura transaction")?;

                    // Create a temporary file (auto-deleted when dropped)
                    let ballots_temp_file = NamedTempFile::new()
                        .map_err(|error| anyhow!("Failed to create temp file {}", error))?;
                    event!(
                        Level::INFO,
                        "Creating temporary file for ballots with path {:?}",
                        ballots_temp_file.path()
                    );

                    // Backstop for the tally-session guard: never extract
                    // ballots while this contest area has an unresolved vote.
                    let tenant_uuid = parse_uuid_v4(&tenant_id_clone)
                        .with_context(|| "Error parsing tenant_id")?;
                    let election_event_uuid = parse_uuid_v4(&election_event_id_clone)
                        .with_context(|| "Error parsing election_event_id")?;
                    let election_uuid = parse_uuid_v4(&tally_session_contest.election_id)
                        .with_context(|| "Error parsing election_id")?;
                    let area_uuid = parse_uuid_v4(&tally_session_contest.area_id)
                        .with_context(|| "Error parsing area_id")?;
                    let unresolved_count = count_unresolved_cast_votes(
                        &hasura_transaction_clone,
                        &tenant_uuid,
                        &election_event_uuid,
                        &election_uuid,
                        &area_uuid,
                    )
                    .await?;
                    if unresolved_count > 0 {
                        return Err(anyhow!(
                            "Refusing to extract ballots for election {} area {}: \
                             {unresolved_count} cast vote(s) have an unresolved Datafix outcome",
                            tally_session_contest.election_id,
                            tally_session_contest.area_id,
                        ));
                    }

                    find_area_ballots(
                        &hasura_transaction_clone,
                        &tenant_id_clone,
                        &election_event_id_clone,
                        &tally_session_contest.area_id,
                        &tally_session_contest.election_id,
                        &ballots_temp_file.path().to_path_buf(),
                    )
                    .await?;

                    let ballots_temp_file = ballots_temp_file.reopen()?;

                    // Create a temporary file (auto-deleted when dropped)
                    let users_temp_file = NamedTempFile::new()
                        .map_err(|error| anyhow!("Failed to create temp file: {}", error))?;
                    event!(
                        Level::INFO,
                        "Creating temporary file for users with path {:?}",
                        users_temp_file.path()
                    );

                    let election_alias =
                        match election_ids_alias_clone.get(&tally_session_contest.election_id) {
                            Some(alias) => alias,
                            None => "",
                        }
                        .to_string();

                    list_keycloak_enabled_users_by_area_id_and_authorized_elections(
                        &keycloak_transaction_clone,
                        &realm_clone,
                        &tally_session_contest.area_id,
                        &election_alias,
                        &users_temp_file.path().to_path_buf(),
                        multiplicity_column,
                    )
                    .await?;

                    let users_temp_file = users_temp_file.reopen()?;

                    // Use a join function to filter and extract the ballot content
                    let ballots_output_index = 1;
                    let ballots_channel_index = 2;
                    let ballots_join_indexes = 0;
                    let users_join_idexes = 0;
                    let contest_id = tally_session_contest.contest_id.clone();

                    // At most one multiplicity column is emitted by the voter
                    // dump, always at index 1.
                    let multiplicity_source = match multiplicity_column {
                        VoterMultiplicityColumn::DelegateCount => {
                            Some(MultiplicitySource::DelegateCount(1))
                        }
                        VoterMultiplicityColumn::VoteWeight => {
                            Some(MultiplicitySource::VoteWeight(1))
                        }
                        VoterMultiplicityColumn::None => None,
                    };

                    // Stream excluded records: an empty census can make every
                    // ballot auditable, so retaining them all would grow memory.
                    let audit_file = NamedTempFile::new()?;
                    let mut audit_writer = BufWriter::new(audit_file.as_file());
                    let merge_result = merge_join_csv(
                        &ballots_temp_file,
                        &users_temp_file,
                        ballots_join_indexes,
                        users_join_idexes,
                        ballots_output_index,
                        Some(ballots_channel_index),
                        multiplicity_source,
                        Some(3), // cast-vote status
                        Some(4), // cast-vote UUID
                        |ballot| {
                            write_ballot(
                                &mut audit_writer,
                                &ballot,
                                &contest_encryption_policy_clone,
                            )
                        },
                    )?;

                    audit_writer.flush()?;
                    drop(audit_writer);

                    // Which of this area's batches are already on the board.
                    // Scanned over the whole run only when weighting is on:
                    // rows allocated before this layout existed sit one apart,
                    // and only a weighted row is guaranteed to own a full run,
                    // so a wider scan would read a neighbour's batch as this
                    // area's. The run is the session's own: one created
                    // before the layout widened owns fewer batches than one
                    // created now.
                    let base_batch = tally_session_contest.session_id as BatchNumber;
                    let scanned_offsets = if is_voter_weighted { weight_batches } else { 1 };
                    let posted_mask: u64 =
                        posted_batches_mask(&posted_ballots_clone, base_batch, scanned_offsets);

                    // Which of this area's batches will exist. A weight sets
                    // the bits of the batches its voter's ciphertext goes into,
                    // so the union over voters is exactly the set of non-empty
                    // batches. Computed here rather than beside the posting
                    // because the annotations record it whether or not this run
                    // is the one that posts them.
                    let weight_bit_mask: Option<u64> = if is_voter_weighted {
                        let union = merge_result.ballot_contents.iter().try_fold(
                            0u64,
                            |acc, (_, weight)| -> Result<u64> {
                                // Same refusal the split makes, so the mask can
                                // never claim a batch the split would not fill.
                                let bits = weight_batch_offsets(*weight, weight_batches)
                                    .with_context(|| {
                                        format!(
                                            "Election {} area {}",
                                            tally_session_contest.election_id,
                                            tally_session_contest.area_id,
                                        )
                                    })?
                                    .map(|bit| 1u64 << bit)
                                    .sum::<u64>();
                                Ok(acc | bits)
                            },
                        )?;
                        // No ballots at all: keep the single empty batch this
                        // area would have had without weighting, so the tally
                        // still has something to wait for.
                        let computed = if union == 0 { 1 } else { union };

                        // A batch on the board that these weights do not
                        // produce means the weights changed since it was
                        // posted. There is no mask that counts such a board
                        // correctly: including the batch counts those voters
                        // under their old weight *and* their new one, since
                        // the same ciphertext sits in both sets of batches,
                        // and excluding it drops votes that braid will mix and
                        // publish anyway. The board is append-only, so neither
                        // is repairable here. The refusal itself is below,
                        // beside the rest of the reconciliation, so that no
                        // batch is appended to the board by a run that then
                        // refuses.
                        Some(computed)
                    } else {
                        // Absent for every other policy, which leaves the stored
                        // annotations byte-identical to what they were before
                        // weighting existed.
                        None
                    };

                    {
                        // One vector per batch this area owns. Under
                        // weighting a voter contributes at most one ciphertext
                        // to each, so no batch is larger than the electorate
                        // however large the weights are; every other policy
                        // fills only the first.
                        let mut batches: Vec<Vec<Ciphertext<RistrettoCtx>>> =
                            vec![Vec::new(); scanned_offsets as usize];
                        for (ballot_str, multiplicity) in merge_result.ballot_contents {
                            let ciphertext: Ciphertext<RistrettoCtx> =
                                if ContestEncryptionPolicy::MULTIPLE_CONTESTS
                                    == contest_encryption_policy_clone
                                {
                                    let hashable_multi_ballot: HashableMultiBallot =
                                        deserialize_str(&ballot_str)?;

                                    let hashable_multi_ballot_contests = hashable_multi_ballot
                                        .deserialize_contests()
                                        .map_err(|err| anyhow!("{:?}", err))?;
                                    Some(hashable_multi_ballot_contests.ciphertext)
                                } else {
                                    let hashable_ballot: HashableBallot =
                                        deserialize_str(&ballot_str)?;
                                    let contests = hashable_ballot
                                        .deserialize_contests()
                                        .map_err(|err| anyhow!("{:?}", err))?;
                                    contests
                                        .iter()
                                        .find(|contest| {
                                            contest.contest_id
                                                == contest_id.clone().unwrap_or_default()
                                        })
                                        .map(|contest| contest.ciphertext.clone())
                                }
                                .ok_or(anyhow!("Could not get ciphertext"))?;
                            if is_voter_weighted {
                                // The ciphertext appears once in the batch for
                                // each bit the weight sets, and the tally
                                // multiplies batch `bit` by 2^bit. Summing those
                                // multipliers over the set bits reconstructs the
                                // weight, so the count is exact -- and because no
                                // batch ever holds the same ciphertext twice, the
                                // board shows no repetition to read a weight off.
                                for bit in weight_batch_offsets(multiplicity, weight_batches)? {
                                    batches[bit as usize].push(ciphertext.clone());
                                }
                            } else {
                                // Delegated voting still repeats within the one
                                // batch, exactly as it did before weighting.
                                batches[0]
                                    .extend(std::iter::repeat_n(ciphertext, multiplicity as usize));
                            }
                        }

                        // Reconcile against the board before appending
                        // anything to it. A run that is going to refuse must not
                        // first post a batch, because the board is append-only
                        // and braid mixes and publishes whatever carries a
                        // Ballots message -- a refusal that leaves a one-ballot
                        // batch behind is worse than the state it refused.
                        for bit in 0..scanned_offsets {
                            if posted_mask & (1u64 << bit) == 0 {
                                continue;
                            }
                            let posted = posted_ballots_clone
                                .get(&(base_batch + bit as BatchNumber))
                                .map(|index| &board_messages_clone[*index])
                                .and_then(|message| message.artifact.clone())
                                .and_then(|artifact| {
                                    Ballots::<RistrettoCtx>::strand_deserialize(&artifact).ok()
                                })
                                .map(|ballots| ballots.ciphertexts.0);
                            let built = batches
                                .get(bit as usize)
                                .map(|built| built.as_slice())
                                .unwrap_or_default();

                            // Compares the ciphertexts themselves, not their
                            // number, so weights permuted between two voters --
                            // a voters file re-imported one row out of step --
                            // is caught even though every batch keeps its size.
                            if BatchReconciliation::Diverged
                                != reconcile_batch(posted.as_deref(), built)
                            {
                                continue;
                            }

                            if is_voter_weighted {
                                return Err(anyhow!(
                                    "Election {} area {} already has ballots on the board in \
                                     weight batch offset {bit} that these voters and weights do \
                                     not produce. Something changed since the ballots were \
                                     extracted -- a vote weight, or who may vote. The board is \
                                     append-only, so the ballots already on it will be mixed and \
                                     published whatever this tally counts; the tally can only \
                                     proceed once this area's voters and weights produce them \
                                     again",
                                    tally_session_contest.election_id,
                                    tally_session_contest.area_id,
                                ));
                            }
                            event!(
                                Level::WARN,
                                "Batch {} for election {} area {} is already on the board with \
                                 {} ballots and will be counted as it is, but this run built \
                                 {}. The census recorded now will differ from what is tallied",
                                base_batch + bit as BatchNumber,
                                tally_session_contest.election_id,
                                tally_session_contest.area_id,
                                posted.as_ref().map_or(0, |posted| posted.len()), // always Some here
                                built.len(),
                            );
                        }

                        let mut board = board_clients_clone.take(get_b3_pgsql_client).await?;
                        for (bit, ciphertexts) in batches.into_iter().enumerate() {
                            // Post exactly the batches the mask names, so the
                            // tally waits for exactly what was posted. Every
                            // masked batch is non-empty except in the one case
                            // the mask is forced to 1: an area with no ballots
                            // at all, which posts a single empty batch just as
                            // it did before weighting existed. Without weighting
                            // the mask is absent and batch 0 is always posted.
                            let is_expected = weight_bit_mask
                                .map(|mask| mask & (1u64 << bit) != 0)
                                .unwrap_or(bit == 0);
                            // Already reconciled above; `add_ballots_to_board`
                            // would skip it anyway.
                            if !is_expected || posted_mask & (1u64 << bit) != 0 {
                                continue;
                            }
                            event!(
                                Level::INFO,
                                "insertable_ballots len: {:?} for batch offset {}",
                                ciphertexts.len(),
                                bit
                            );
                            // The mix hides a ballot among the others in its
                            // batch, and a batch this small has few others, so
                            // its decrypted votes are close to individually
                            // attributable. This is one way a voter can be
                            // isolated, not the only one -- comparing two
                            // batches whose memberships differ by one voter
                            // exposes that voter however large both are -- so a
                            // silent run is not evidence of the opposite. Not a
                            // refusal: the dump runs after voting has closed,
                            // where refusing would leave no remedy, and this
                            // policy already publishes the weights.
                            if is_voter_weighted
                                && !ciphertexts.is_empty()
                                && ciphertexts.len() < MIN_WEIGHT_BATCH_ANONYMITY
                            {
                                event!(
                                    Level::WARN,
                                    "Weight batch offset {} for election {} area {} holds only \
                                     {} ballot(s), so its decrypted votes are close to \
                                     individually attributable to the voters whose weight sets \
                                     bit {}",
                                    bit,
                                    tally_session_contest.election_id,
                                    tally_session_contest.area_id,
                                    ciphertexts.len(),
                                    bit
                                );
                            }
                            add_ballots_to_board(
                                &protocol_manager_arc_clone, // Use the Arc clone here
                                &mut board,
                                &board_name_clone,
                                &posted_ballots_batches_clone,
                                &configuration_clone,
                                public_key_hash_clone.clone(),
                                selected_trustees_clone.clone(),
                                ciphertexts,
                                base_batch + bit as BatchNumber,
                            )
                            .await?;
                        }
                        board_clients_clone.give_back(board);
                    }

                    // Finish validation and board posting before uploading the
                    // audit snapshot, so failures there leave no S3 object.
                    let auditable_ballots_document_id = save_auditable_ballots(
                        &hasura_transaction_clone,
                        &tally_session_contest,
                        &audit_file,
                        merge_result.ballots_without_voter,
                    )
                    .await?;

                    let annotations = TallySessionContestAnnotations {
                        elegible_voters: merge_result.eligible_voters,
                        ballots_without_voter: merge_result.ballots_without_voter,
                        auditable_ballots_document_id: auditable_ballots_document_id.clone(),
                        casted_ballots: merge_result.casted_ballots,
                        votes_by_channel: Some(merge_result.casted_ballots_by_channel),
                        weight_bit_mask,
                    };

                    let annotations = serde_json::to_value(&annotations)?;

                    let updated_tally_session_contest = TallySessionContest {
                        id: tally_session_contest.id.clone(),
                        tenant_id: tally_session_contest.tenant_id.clone(),
                        election_event_id: tally_session_contest.election_event_id.clone(),
                        area_id: tally_session_contest.area_id.clone(),
                        contest_id: tally_session_contest.contest_id.clone(),
                        session_id: tally_session_contest.session_id.clone(),
                        created_at: tally_session_contest.created_at.clone(),
                        last_updated_at: tally_session_contest.last_updated_at.clone(),
                        labels: tally_session_contest.labels.clone(),
                        annotations: Some(annotations),
                        tally_session_id: tally_session_contest.tally_session_id.clone(),
                        election_id: tally_session_contest.election_id.clone(),
                    };

                    if let Err(error) = hasura_transaction_clone.commit().await {
                        if let Some(document_id) = &auditable_ballots_document_id {
                            // Connection errors (08xxx) and statement completion
                            // unknown (40003) do not establish whether COMMIT
                            // succeeded. Never delete their possibly committed file.
                            if error.as_db_error().is_some_and(|db_error| {
                                let code = db_error.code().code();
                                !code.starts_with("08") && code != "40003"
                            }) {
                                remove_auditable_upload(&tally_session_contest, document_id).await;
                            } else {
                                event!(
                                    Level::WARN,
                                    document_id,
                                    "Audit snapshot commit outcome is unknown; retaining upload"
                                );
                            }
                        }
                        return Err(error.into());
                    }
                    Ok(updated_tally_session_contest)
                })
            })
        });

    run_in_order_bounded(tasks, get_worker_threads()).await
}

/// Awaits the spawned `tasks`, at most `limit` at once, starting the next as
/// soon as any of them finishes, whatever its position. Returns their results
/// in the order of `tasks`. After an error no more tasks are started, the ones
/// running are awaited, and the first error in the order of `tasks` is
/// returned. A task is only started (spawned) when the iterator yields it.
pub async fn run_in_order_bounded<T, I>(tasks: I, limit: usize) -> Result<Vec<T>>
where
    I: IntoIterator<Item = JoinHandle<Result<T>>>,
{
    let mut tasks = tasks.into_iter().enumerate();
    let failed = AtomicBool::new(false);
    // `take_while` would take, and so start, one more task before it stops.
    let until_failure = std::iter::from_fn(|| {
        if failed.load(Ordering::Relaxed) {
            return None;
        }
        tasks.next()
    });
    let mut results: Vec<(usize, Result<T>)> = futures::stream::iter(until_failure)
        .map(|(index, task)| async move {
            let result = task
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result);
            (index, result)
        })
        .buffer_unordered(limit.max(1))
        .inspect(|(_, result)| {
            if result.is_err() {
                failed.store(true, Ordering::Relaxed);
            }
        })
        .collect()
        .await;
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// The position on the board of the first Ballots message of each batch, so
/// that each contest area finds its posted batches without scanning the whole
/// board: there is a contest area per area, and messages several times that.
pub fn posted_ballots_by_batch(board_messages: &[Message]) -> HashMap<BatchNumber, usize> {
    let mut posted: HashMap<BatchNumber, usize> = HashMap::new();
    for (index, message) in board_messages.iter().enumerate() {
        if StatementType::Ballots == message.statement.get_kind() {
            posted
                .entry(message.statement.get_batch_number())
                .or_insert(index);
        }
    }
    posted
}

/// Which of a contest area's batches, the `scanned_offsets` starting at
/// `base_batch`, already have a Ballots message, as a bitmask over the offset.
pub fn posted_batches_mask(
    posted_ballots: &HashMap<BatchNumber, usize>,
    base_batch: BatchNumber,
    scanned_offsets: u32,
) -> u64 {
    (0..scanned_offsets)
        .filter(|bit| posted_ballots.contains_key(&(base_batch + *bit as BatchNumber)))
        .fold(0u64, |acc, bit| acc | (1u64 << bit))
}

#[instrument(skip_all, err)]
pub async fn get_elections_end_dates(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashMap<String, Option<DateTime<Utc>>>> {
    // Use ballot publications instead?
    let elections = get_elections(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|err| anyhow!("Error getting elections {:?}", err))?;

    let elections_dates: HashMap<String, Option<DateTime<_>>> = elections
        .into_iter()
        .map(|election| {
            let election_presentation: ElectionPresentation = election
                .presentation
                .clone()
                .map(|presentation| deserialize_value(presentation))
                .transpose()
                .map_err(|err| anyhow!("Error parsing election presentation {:?}", err))?
                .unwrap_or(Default::default());
            let current_dates = election_presentation
                .dates
                .clone()
                .unwrap_or(Default::default());
            let end_date = current_dates
                .end_date
                .clone()
                .map(|val| ISO8601::to_date_utc(&val).ok())
                .flatten();
            Ok((election.id, end_date))
        })
        .collect::<Result<HashMap<_, _>>>()
        .map_err(|err| anyhow!("Error parsing election dates {:?}", err))?;
    Ok(elections_dates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::weight_batches::test_messages::board_message;

    mod bounded {
        use super::super::run_in_order_bounded;
        use anyhow::anyhow;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::time::Instant;

        struct Run {
            result: anyhow::Result<Vec<usize>>,
            elapsed: Duration,
            started: usize,
            most_running: usize,
            still_running: usize,
        }

        /// Runs one task per entry of `millis`, each taking that long. The
        /// tasks in `failing` then return an error. The tests pause the
        /// clock, so the order in which tasks finish is always the same.
        async fn run(millis: &[u64], limit: usize, failing: &[usize]) -> Run {
            let started = AtomicUsize::new(0);
            let running = Arc::new(AtomicUsize::new(0));
            let most_running = Arc::new(AtomicUsize::new(0));
            let tasks = millis.iter().enumerate().map(|(index, millis)| {
                started.fetch_add(1, Ordering::SeqCst);
                let duration = Duration::from_millis(*millis);
                let fails = failing.contains(&index);
                let (running, most_running) = (running.clone(), most_running.clone());
                tokio::spawn(async move {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most_running.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(duration).await;
                    running.fetch_sub(1, Ordering::SeqCst);
                    if fails {
                        return Err(anyhow!("task {index} failed"));
                    }
                    Ok(index)
                })
            });
            let clock = Instant::now();
            let result = run_in_order_bounded(tasks, limit).await;
            Run {
                result,
                elapsed: clock.elapsed(),
                started: started.load(Ordering::SeqCst),
                most_running: most_running.load(Ordering::SeqCst),
                still_running: running.load(Ordering::SeqCst),
            }
        }

        fn uneven_millis(count: u64) -> Vec<u64> {
            (0..count).map(|index| 1 + (count - index) % 4).collect()
        }

        #[tokio::test(start_paused = true)]
        async fn results_keep_the_input_order() {
            let run = run(&uneven_millis(50), 4, &[]).await;
            assert_eq!(run.result.unwrap(), (0..50).collect::<Vec<_>>());
        }

        #[tokio::test(start_paused = true)]
        async fn no_more_than_the_limit_run_at_once() {
            let run = run(&uneven_millis(50), 3, &[]).await;
            assert!(run.result.is_ok());
            assert_eq!(run.most_running, 3);
        }

        /// The short tasks run one after another beside the long one, instead
        /// of waiting for it.
        #[tokio::test(start_paused = true)]
        async fn a_long_task_does_not_hold_back_the_next_ones() {
            let run = run(&[1_000, 100, 100, 100, 100], 2, &[]).await;
            assert_eq!(run.result.unwrap(), vec![0, 1, 2, 3, 4]);
            assert!(
                run.elapsed < Duration::from_millis(1_050),
                "{:?}",
                run.elapsed
            );
        }

        #[tokio::test(start_paused = true)]
        async fn no_task_starts_after_an_error() {
            let run = run(&[100, 10, 100, 100, 1, 1, 1, 1], 4, &[1]).await;
            assert_eq!(run.result.unwrap_err().to_string(), "task 1 failed");
            assert_eq!(run.started, 4);
        }

        /// Task 2 fails first, but the error is the one of task 0. No task is
        /// left running, so none can post to the board afterwards.
        #[tokio::test(start_paused = true)]
        async fn the_error_is_the_first_in_input_order() {
            let run = run(&[50, 100, 10, 200, 1], 4, &[0, 2]).await;
            assert_eq!(run.result.unwrap_err().to_string(), "task 0 failed");
            assert_eq!(run.still_running, 0);
        }

        #[tokio::test]
        async fn no_tasks_give_no_results() {
            let run = run(&[], 4, &[]).await;
            assert!(run.result.unwrap().is_empty());
            assert_eq!(run.started, 0);
        }

        #[tokio::test(start_paused = true)]
        async fn a_zero_limit_runs_one_at_a_time() {
            let run = run(&uneven_millis(5), 0, &[]).await;
            assert_eq!(run.result.unwrap(), (0..5).collect::<Vec<_>>());
            assert_eq!(run.most_running, 1);
        }
    }

    /// The board scans `posted_ballots_by_batch` and `posted_batches_mask`
    /// replaced.
    fn mask_by_scanning(messages: &[Message], base_batch: BatchNumber, offsets: u32) -> u64 {
        (0..offsets)
            .filter(|bit| {
                let batch = base_batch + *bit as BatchNumber;
                messages.iter().any(|message| {
                    message.statement.get_batch_number() == batch
                        && StatementType::Ballots == message.statement.get_kind()
                })
            })
            .fold(0u64, |acc, bit| acc | (1u64 << bit))
    }

    fn first_by_scanning(messages: &[Message], batch: BatchNumber) -> Option<usize> {
        messages.iter().position(|message| {
            message.statement.get_batch_number() == batch
                && StatementType::Ballots == message.statement.get_kind()
        })
    }

    #[test]
    fn the_posted_batches_index_matches_the_board_scan() {
        // batch 5 posted twice with different artifacts, batch 6 only has
        // non-Ballots messages, batch 8 has nothing
        let messages = vec![
            board_message(StatementType::Mix, 6, 1, None),
            board_message(StatementType::Ballots, 4, 1, Some(vec![4])),
            board_message(StatementType::Ballots, 5, 1, Some(vec![5, 1])),
            board_message(StatementType::Plaintexts, 6, 1, None),
            board_message(StatementType::Ballots, 5, 2, Some(vec![5, 2])),
            board_message(StatementType::DecryptionFactors, 7, 1, None),
            board_message(StatementType::Ballots, 7, 1, None),
            board_message(StatementType::Ballots, 9, 1, Some(vec![9])),
        ];
        let posted = posted_ballots_by_batch(&messages);
        for batch in 0..12 {
            assert_eq!(
                posted.get(&batch).copied(),
                first_by_scanning(&messages, batch),
                "batch {batch}"
            );
        }
        for base in 0..10 {
            for offsets in [1, 3, 17, 32] {
                assert_eq!(
                    posted_batches_mask(&posted, base, offsets),
                    mask_by_scanning(&messages, base, offsets),
                    "base {base}, offsets {offsets}"
                );
            }
        }
        assert_eq!(messages[posted[&5]].artifact, Some(vec![5, 1]));
    }

    /// Every contest area used to scan the whole board, once per batch
    /// offset, and once more for each batch it posted: quadratic in the
    /// number of areas, as the board grows with them.
    #[test]
    fn finding_posted_batches_scales_linearly_in_the_areas() {
        let areas = 50_000usize;
        // about what a finished tally leaves per area: its ballots, mixes,
        // decryption factors and plaintexts
        let kinds = [
            StatementType::Ballots,
            StatementType::Mix,
            StatementType::Mix,
            StatementType::Mix,
            StatementType::DecryptionFactors,
            StatementType::DecryptionFactors,
            StatementType::DecryptionFactors,
            StatementType::Plaintexts,
            StatementType::Plaintexts,
        ];
        let messages: Vec<Message> = (0..areas)
            .flat_map(|area| {
                kinds
                    .iter()
                    .map(move |kind| board_message(kind.clone(), 100 + area * 2, 1, None))
            })
            .collect();

        let start = std::time::Instant::now();
        let posted = posted_ballots_by_batch(&messages);
        let posted_areas = (0..areas)
            .filter(|area| posted_batches_mask(&posted, 100 + area * 2, 1) == 1)
            .count();
        let elapsed = start.elapsed();
        eprintln!(
            "posted batches of {areas} areas over {} messages found in {elapsed:?}",
            messages.len()
        );
        assert_eq!(posted_areas, areas);
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }
}
