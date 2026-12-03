// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
// use crate::hasura::trustee::get_trustees_by_name;
use crate::postgres::cast_vote::count_unresolved_cast_votes;
use crate::postgres::election::get_elections;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::trustee::get_trustees_by_name;
use crate::services::cast_votes::{ciphertext_fingerprint, find_area_ballots, CastVote};
use crate::services::celery_app::get_worker_threads;
use crate::services::ceremonies::auditable_ballots::{
    remove_auditable_upload, save_auditable_ballots, write_ballot,
};
use crate::services::database::{get_hasura_pool, get_keycloak_pool, PgConfig};
use crate::services::election::get_election_event_elections;
use crate::services::join::merge_join_csv;
use crate::services::join::{add_channel_count, MultiplicitySource};
use crate::services::protocol_manager::*;
use crate::services::public_keys::deserialize_public_key;
use crate::services::users::{
    list_keycloak_enabled_users_by_area_id_and_authorized_elections, VoterMultiplicityColumn,
};
use crate::services::weight_batches::{
    reconcile_batch, repeats_more_than, weight_batch_offsets, BatchReconciliation,
};
use anyhow::{anyhow, Context, Result};
use b3::messages::artifact::Ballots;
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
use sequent_core::types::keycloak::{
    MAX_TOTAL_VOTE_WEIGHT, MIN_WEIGHT_BATCH_ANONYMITY, VOTE_WEIGHT_BATCHES,
};
use sequent_core::types::participation::{ParticipationChannel, VotesByChannel};
use serde_json::json;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::io::{BufWriter, Write};
use strand::backend::ristretto::RistrettoCtx;
use strand::elgamal::Ciphertext;
use strand::hash::Hash;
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
    tally_session_contests: Vec<TallySessionContest>,
    contest_encryption_policy: ContestEncryptionPolicy,
    delegated_voting_policy: DelegatedVotingPolicy,
    weighted_voting_policy: WeightedVotingPolicy,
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
    let mut board_client = get_b3_pgsql_client().await?;
    let board_messages =
        Arc::new(get_board_messages::<RistrettoCtx>(board_name, &mut board_client).await?);
    let manager_pk = strand::signature::StrandSignaturePk::from_sk(&protocol_manager.signing_key)?;
    let configuration = get_configuration(&board_messages, &manager_pk)?;
    let public_key_hash = get_public_key_hash::<RistrettoCtx>(&board_messages, &configuration)?;
    let selected_trustees: TrusteeSet =
        generate_trustee_set(&configuration, deserialized_trustee_pks.clone());

    let election_ids_alias: HashMap<String, String> =
        get_election_event_elections(&hasura_transaction, tenant_id, election_event_id)
            .await?
            .into_iter()
            .filter_map(|election| election.external_id.map(|x| (election.id.clone(), x)))
            .collect();

    // Collect all futures for parallel execution
    let mut tally_session_contests_updated = Vec::with_capacity(tally_session_contests.len());

    for tally_session_contest_batch in tally_session_contests.chunks(get_worker_threads()) {
        let mut tasks = Vec::with_capacity(get_worker_threads());
        let tally_session_contest_batch = tally_session_contest_batch.to_vec();

        for tally_session_contest in tally_session_contest_batch {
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
            let multiplicity_column = if delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
                VoterMultiplicityColumn::DelegateCount
            } else if is_voter_weighted {
                VoterMultiplicityColumn::VoteWeight
            } else {
                VoterMultiplicityColumn::None
            };

            let task = tokio::task::spawn_blocking(move || {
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

                    let ballot_count = merge_result.ballot_contents.len();
                    let ContestCiphertexts {
                        ciphertexts: contest_ciphertexts,
                        repeated_by_channel,
                    } = contest_ciphertexts(
                        merge_result.ballot_contents,
                        &contest_encryption_policy_clone,
                        &contest_id.unwrap_or_default(),
                    )?;
                    // The channel totals must add up to the ballots the tally
                    // counts, or Velvet refuses the area.
                    let votes_by_channel = counted_votes_by_channel(
                        merge_result.casted_ballots_by_channel,
                        &repeated_by_channel,
                    )?;
                    let repeated_ciphertexts = ballot_count - contest_ciphertexts.len();
                    if repeated_ciphertexts > 0 {
                        event!(
                            Level::WARN,
                            "{repeated_ciphertexts} ballot(s) for election {}, contest {}, area {} \
                             repeat a ciphertext of another ballot; each ciphertext is counted once",
                            tally_session_contest.election_id,
                            tally_session_contest.contest_id.clone().unwrap_or_default(),
                            tally_session_contest.area_id,
                        );
                    }

                    // Checked before anything is posted, so a run that would
                    // be refused does not leave batches on an append-only
                    // board. Only weighting can inflate this beyond the ballot
                    // count, so the cap must not constrain an election that is
                    // not using it. Weighting no longer grows the mix batch --
                    // it grows the plaintexts the tally expands after mixing --
                    // so this bounds that expansion rather than the shuffle.
                    let total_weight: u64 = contest_ciphertexts
                        .iter()
                        .map(|(_, multiplicity)| *multiplicity)
                        .sum();
                    if is_voter_weighted && total_weight > MAX_TOTAL_VOTE_WEIGHT {
                        return Err(anyhow!(
                            "Refusing to tally a summed vote weight of \
                             {total_weight} for election {} area {}: the maximum \
                             is {MAX_TOTAL_VOTE_WEIGHT}. This bounds the votes \
                             the tally expands after mixing, not the mix itself. \
                             It cannot be resolved without rescaling the weights \
                             of the voters in this area, which changes the result",
                            tally_session_contest.election_id,
                            tally_session_contest.area_id,
                        ));
                    }

                    // Which of this area's batches are already on the board.
                    // Scanned over the whole run only when weighting is on:
                    // rows allocated before this layout existed sit one apart,
                    // and only a weighted row is guaranteed to own a full run,
                    // so a wider scan would read a neighbour's batch as this
                    // area's.
                    let base_batch = tally_session_contest.session_id as BatchNumber;
                    let scanned_offsets = if is_voter_weighted {
                        VOTE_WEIGHT_BATCHES
                    } else {
                        1
                    };
                    let posted_mask: u32 = (0..scanned_offsets)
                        .filter(|bit| {
                            let batch = base_batch + *bit as BatchNumber;
                            board_messages_clone.iter().any(|message| {
                                message.statement.get_batch_number() == batch
                                    && StatementType::Ballots == message.statement.get_kind()
                            })
                        })
                        .fold(0u32, |acc, bit| acc | (1u32 << bit));

                    // Which of this area's batches will exist. A weight sets
                    // the bits of the batches its voter's ciphertext goes into,
                    // so the union over voters is exactly the set of non-empty
                    // batches. Computed here rather than beside the posting
                    // because the annotations record it whether or not this run
                    // is the one that posts them.
                    let weight_bit_mask: Option<u32> = if is_voter_weighted {
                        let union = contest_ciphertexts.iter().try_fold(
                            0u64,
                            |acc, (_, weight)| -> Result<u64> {
                                // Same refusal the split makes, so the mask can
                                // never claim a batch the split would not fill.
                                let bits = weight_batch_offsets(*weight)?
                                    .map(|bit| 1u64 << bit)
                                    .sum::<u64>();
                                Ok(acc | bits)
                            },
                        )?;
                        // No ballots at all: keep the single empty batch this
                        // area would have had without weighting, so the tally
                        // still has something to wait for.
                        let computed = if union == 0 { 1 } else { union as u32 };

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
                            vec![Vec::new(); VOTE_WEIGHT_BATCHES as usize];
                        for (ciphertext, multiplicity) in contest_ciphertexts {
                            if is_voter_weighted {
                                // The ciphertext appears once in the batch for
                                // each bit the weight sets, and the tally
                                // multiplies batch `bit` by 2^bit. Summing those
                                // multipliers over the set bits reconstructs the
                                // weight, so the count is exact -- and because no
                                // batch ever holds the same ciphertext twice, the
                                // board shows no repetition to read a weight off.
                                for bit in weight_batch_offsets(multiplicity)? {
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
                            if posted_mask & (1u32 << bit) == 0 {
                                continue;
                            }
                            let posted = board_messages_clone
                                .iter()
                                .find(|message| {
                                    message.statement.get_batch_number()
                                        == base_batch + bit as BatchNumber
                                        && StatementType::Ballots == message.statement.get_kind()
                                })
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
                            let posted_count = posted.as_ref().map_or(0, |posted| posted.len()); // always Some here
                            // The channel totals recorded below count what this
                            // run built, and Velvet refuses an area whose totals
                            // do not add up to the ballots it decrypts. A batch
                            // posted with another count leaves this session no
                            // totals to record, and one that repeats a
                            // ciphertext more often than this run counts it --
                            // posted before a ciphertext several voters cast was
                            // counted once -- counts the copies whatever its
                            // size. A new session posts its own batches.
                            if posted_count != built.len()
                                || repeats_more_than(posted.as_deref().unwrap_or_default(), built)?
                            {
                                return Err(anyhow!(
                                    "Election {} area {} already has {posted_count} ballots on \
                                     the board in batch {} that this run's {} do not match: a \
                                     different number, or a ciphertext repeated more often than \
                                     this run counts it. The board is append-only, so this tally \
                                     session cannot finish; start a new tally session",
                                    tally_session_contest.election_id,
                                    tally_session_contest.area_id,
                                    base_batch + bit as BatchNumber,
                                    built.len(),
                                ));
                            }
                            event!(
                                Level::WARN,
                                "Batch {} for election {} area {} is already on the board with \
                                 {posted_count} ballots that differ from the ones this run built, \
                                 and will be counted as it is",
                                base_batch + bit as BatchNumber,
                                tally_session_contest.election_id,
                                tally_session_contest.area_id,
                            );
                        }

                        let mut board = get_b3_pgsql_client().await?;
                        for (bit, ciphertexts) in batches.into_iter().enumerate() {
                            // Post exactly the batches the mask names, so the
                            // tally waits for exactly what was posted. Every
                            // masked batch is non-empty except in the one case
                            // the mask is forced to 1: an area with no ballots
                            // at all, which posts a single empty batch just as
                            // it did before weighting existed. Without weighting
                            // the mask is absent and batch 0 is always posted.
                            let is_expected = weight_bit_mask
                                .map(|mask| mask & (1u32 << bit) != 0)
                                .unwrap_or(bit == 0);
                            // Already reconciled above; `add_ballots_to_board`
                            // would skip it anyway.
                            if !is_expected || posted_mask & (1u32 << bit) != 0 {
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
                                &board_messages_clone, // Use the cloned board_messages
                                &configuration_clone,
                                public_key_hash_clone.clone(),
                                selected_trustees_clone.clone(),
                                ciphertexts,
                                base_batch + bit as BatchNumber,
                            )
                            .await?;
                        }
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
                        votes_by_channel: Some(votes_by_channel),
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
            });
            tasks.push(task);
        }
        // Await all tasks and collect results
        let mut tally_session_contest_to_add: Vec<TallySessionContest> =
            futures::future::try_join_all(tasks)
                .await?
                .into_iter()
                .collect::<Result<Vec<_>>>()?;

        tally_session_contests_updated.append(&mut tally_session_contest_to_add);
    }

    Ok(tally_session_contests_updated)
}

/// The tallied contest's ciphertexts of an area, each held once.
#[derive(Debug, PartialEq)]
struct ContestCiphertexts {
    /// `(ciphertext, multiplicity)`, in the order of the first ballot holding
    /// each ciphertext.
    ciphertexts: Vec<(Ciphertext<RistrettoCtx>, u64)>,
    /// What the repeats no longer add to the batch, by the channel of the
    /// ballot they came from.
    repeated_by_channel: VotesByChannel,
}

/// Reads the ciphertext each ballot holds for the tallied contest, paired with
/// the ballot's multiplicity. A ciphertext held by more than one ballot is kept
/// once, at its first position, with the smallest multiplicity among those
/// ballots, so repeating it neither counts it again nor adds weight to it.
fn contest_ciphertexts(
    ballot_contents: Vec<(String, u64, Option<ParticipationChannel>)>,
    contest_encryption_policy: &ContestEncryptionPolicy,
    contest_id: &str,
) -> Result<ContestCiphertexts> {
    let mut ciphertexts: Vec<(Ciphertext<RistrettoCtx>, u64)> = Vec::new();
    let mut channels: Vec<Option<ParticipationChannel>> = Vec::new();
    let mut positions: HashMap<Hash, usize> = HashMap::new();
    let mut repeated_by_channel = VotesByChannel::new();
    for (ballot_str, multiplicity, channel) in ballot_contents {
        let ciphertext: Ciphertext<RistrettoCtx> =
            if ContestEncryptionPolicy::MULTIPLE_CONTESTS == *contest_encryption_policy {
                let hashable_multi_ballot: HashableMultiBallot = deserialize_str(&ballot_str)?;

                let hashable_multi_ballot_contests = hashable_multi_ballot
                    .deserialize_contests()
                    .map_err(|err| anyhow!("{:?}", err))?;
                Some(hashable_multi_ballot_contests.ciphertext)
            } else {
                let hashable_ballot: HashableBallot = deserialize_str(&ballot_str)?;
                let contests = hashable_ballot
                    .deserialize_contests()
                    .map_err(|err| anyhow!("{:?}", err))?;
                contests
                    .iter()
                    .find(|contest| contest.contest_id == contest_id)
                    .map(|contest| contest.ciphertext.clone())
            }
            .ok_or_else(|| {
                anyhow!(
                    "Could not get the ciphertext of contest {contest_id} from a ballot \
                     ({contest_encryption_policy:?})"
                )
            })?;
        let fingerprint = ciphertext_fingerprint(&ciphertext)
            .map_err(|err| anyhow!("Could not fingerprint ciphertext: {err:?}"))?;
        match positions.entry(fingerprint) {
            Entry::Occupied(position) => {
                let position = *position.get();
                let (Some((_, kept)), Some(kept_channel)) =
                    (ciphertexts.get_mut(position), channels.get(position))
                else {
                    return Err(anyhow!("Lost the position of a repeated ciphertext"));
                };
                // The kept ballot drops to the smallest multiplicity, and the
                // repeat adds nothing.
                let reduction = kept.saturating_sub(multiplicity);
                if reduction > 0 {
                    *kept -= reduction;
                    add_channel_count(&mut repeated_by_channel, kept_channel.as_ref(), reduction)?;
                }
                add_channel_count(&mut repeated_by_channel, channel.as_ref(), multiplicity)?;
            }
            Entry::Vacant(position) => {
                position.insert(ciphertexts.len());
                ciphertexts.push((ciphertext, multiplicity));
                channels.push(channel);
            }
        }
    }
    Ok(ContestCiphertexts {
        ciphertexts,
        repeated_by_channel,
    })
}

/// The channel totals of the ballots the tally counts: those cast, less what
/// repeated ciphertexts no longer add. A channel left with nothing is dropped.
fn counted_votes_by_channel(
    mut cast: VotesByChannel,
    repeated: &VotesByChannel,
) -> Result<VotesByChannel> {
    for (channel, repeated_count) in repeated {
        let total = cast.get_mut(channel).ok_or_else(|| {
            anyhow!(
                "Repeated ciphertexts of channel {} that has no ballots",
                channel.as_str()
            )
        })?;
        *total = total.checked_sub(*repeated_count).ok_or_else(|| {
            anyhow!(
                "Repeated ciphertexts exceed the ballots of channel {}",
                channel.as_str()
            )
        })?;
        if *total == 0 {
            cast.remove(channel);
        }
    }
    Ok(cast)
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
    use sequent_core::ballot::{HashableBallotContest, VotingStatusChannel, TYPES_VERSION};
    use sequent_core::encrypt::DEFAULT_PLAINTEXT_LABEL;
    use strand::context::Ctx;
    use strand::elgamal::{PrivateKey, PublicKey};

    const CONTEST_ID: &str = "contest";

    fn encrypted_contest(contest_id: &str) -> HashableBallotContest<RistrettoCtx> {
        let ctx = RistrettoCtx;
        let mut rng = ctx.get_rng();
        let secret_key = PrivateKey::gen(&ctx);
        let public_key = PublicKey::from_element(secret_key.pk_element(), &ctx);
        let (ciphertext, proof, _) = public_key
            .encrypt_and_pok(&ctx.rnd(&mut rng), &DEFAULT_PLAINTEXT_LABEL)
            .unwrap();
        HashableBallotContest {
            contest_id: contest_id.to_string(),
            ciphertext,
            proof,
        }
    }

    fn ballot(issue_date: &str, contests: Vec<HashableBallotContest<RistrettoCtx>>) -> String {
        serde_json::to_string(&HashableBallot {
            version: TYPES_VERSION,
            issue_date: issue_date.to_string(),
            contests: HashableBallot::serialize_contests(&contests).unwrap(),
            config: "style".to_string(),
            ballot_style_hash: "style-hash".to_string(),
        })
        .unwrap()
    }

    fn online() -> ParticipationChannel {
        VotingStatusChannel::ONLINE.into()
    }

    fn kiosk() -> ParticipationChannel {
        VotingStatusChannel::KIOSK.into()
    }

    #[test]
    fn ciphertext_cast_by_several_voters_enters_the_batch_once() {
        let original = encrypted_contest(CONTEST_ID);
        let other = encrypted_contest(CONTEST_ID);
        let ballots = vec![
            (
                ballot("2026-01-01", vec![original.clone()]),
                3,
                Some(online()),
            ),
            (
                ballot("2026-01-02", vec![original.clone(), encrypted_contest("x")]),
                1,
                Some(kiosk()),
            ),
            (ballot("2026-01-03", vec![other.clone()]), 2, Some(online())),
        ];

        let result = contest_ciphertexts(
            ballots,
            &ContestEncryptionPolicy::SINGLE_CONTEST,
            CONTEST_ID,
        )
        .unwrap();

        assert_eq!(
            result.ciphertexts,
            vec![(original.ciphertext, 1), (other.ciphertext, 2)]
        );
        // The first ballot keeps 1 of its 3, and the repeat adds nothing.
        assert_eq!(
            result.repeated_by_channel,
            VotesByChannel::from([(online(), 2), (kiosk(), 1)])
        );
    }

    #[test]
    fn distinct_ciphertexts_keep_their_order_and_multiplicity() {
        let contests: Vec<_> = (0..3).map(|_| encrypted_contest(CONTEST_ID)).collect();
        let ballots = contests
            .iter()
            .zip([1, 4, 2])
            .map(|(contest, multiplicity)| {
                (
                    ballot("2026-01-01", vec![contest.clone()]),
                    multiplicity,
                    Some(online()),
                )
            })
            .collect();

        let result = contest_ciphertexts(
            ballots,
            &ContestEncryptionPolicy::SINGLE_CONTEST,
            CONTEST_ID,
        )
        .unwrap();

        assert_eq!(
            result,
            ContestCiphertexts {
                ciphertexts: contests
                    .into_iter()
                    .zip([1, 4, 2])
                    .map(|(contest, multiplicity)| (contest.ciphertext, multiplicity))
                    .collect(),
                repeated_by_channel: VotesByChannel::new(),
            }
        );
    }

    /// Velvet refuses an area whose channel totals differ from its counted
    /// and auditable ballots, so a repeat must leave the totals too.
    #[test]
    fn repeated_ciphertext_leaves_the_channel_totals() {
        let original = encrypted_contest(CONTEST_ID);
        let mut ballots_file = NamedTempFile::new().unwrap();
        {
            let mut writer = WriterBuilder::new()
                .has_headers(false)
                .from_writer(&mut ballots_file);
            for (voter, content) in [
                ("voter-a", ballot("2026-01-01", vec![original.clone()])),
                ("voter-b", ballot("2026-01-02", vec![original.clone()])),
                (
                    "voter-z",
                    ballot("2026-01-03", vec![encrypted_contest(CONTEST_ID)]),
                ),
            ] {
                writer
                    .write_record([voter, content.as_str(), "ONLINE"])
                    .unwrap();
            }
            writer.flush().unwrap();
        }
        let mut voters_file = NamedTempFile::new().unwrap();
        write!(voters_file, "voter-a\nvoter-b\n").unwrap();
        voters_file.flush().unwrap();

        let merge_result = merge_join_csv(
            &ballots_file.reopen().unwrap(),
            &voters_file.reopen().unwrap(),
            0,
            0,
            1,
            Some(2),
            None,
            None,
            None,
            |_| Ok(()),
        )
        .unwrap();
        let result = contest_ciphertexts(
            merge_result.ballot_contents,
            &ContestEncryptionPolicy::SINGLE_CONTEST,
            CONTEST_ID,
        )
        .unwrap();
        let votes_by_channel = counted_votes_by_channel(
            merge_result.casted_ballots_by_channel,
            &result.repeated_by_channel,
        )
        .unwrap();

        let counted: u64 = result
            .ciphertexts
            .iter()
            .map(|(_, multiplicity)| *multiplicity)
            .sum();
        assert_eq!(counted, 1);
        assert_eq!(merge_result.ballots_without_voter, 1);
        assert_eq!(votes_by_channel, VotesByChannel::from([(online(), 2)]));
    }

    #[test]
    fn channel_left_with_nothing_is_dropped() {
        let counted = counted_votes_by_channel(
            VotesByChannel::from([(online(), 3), (kiosk(), 1)]),
            &VotesByChannel::from([(kiosk(), 1)]),
        )
        .unwrap();

        assert_eq!(counted, VotesByChannel::from([(online(), 3)]));
    }

    #[test]
    fn repeats_beyond_the_cast_ballots_are_an_error() {
        assert!(counted_votes_by_channel(
            VotesByChannel::from([(online(), 1)]),
            &VotesByChannel::from([(online(), 2)]),
        )
        .is_err());
        assert!(counted_votes_by_channel(
            VotesByChannel::from([(online(), 1)]),
            &VotesByChannel::from([(kiosk(), 1)]),
        )
        .is_err());
    }
}
