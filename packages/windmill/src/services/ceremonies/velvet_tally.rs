// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::area::get_areas_by_ids;
use crate::postgres::area_contest::{export_area_contests, get_area_contests_by_area_contest_ids};
use crate::postgres::candidate::export_candidate_csv;
use crate::postgres::contest::{export_contests, get_contest_by_election_ids};
use crate::postgres::election::{export_elections, get_elections, get_elections_by_ids};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::ReportType;
use crate::postgres::scheduled_event::find_scheduled_event_by_election_event_id;
use crate::services::cast_votes::ElectionCastVotes;
use crate::services::ceremonies::tally_ballot_styles::TallyBallotStyle;
use crate::services::consolidation::acm_json::get_acm_key_pair;
use crate::services::cpu_bound::spawn_cpu_bound;
use crate::services::database::get_hasura_pool;
use crate::services::election_dates::get_election_dates;
use crate::services::rayon_pools::tally_pipe_pool;
use crate::services::reports::ballot_images::BallotImagesTemplate;
use crate::services::reports::report_variables::{get_app_hash, get_app_version, get_report_hash};
use crate::services::reports::template_renderer::{
    ReportOriginatedFrom, ReportOrigins, TemplateRenderer,
};
use crate::services::reports::utils::get_number_format_policy;
use crate::services::tally_sheets::tally::create_tally_sheets_map;
use crate::services::temp_path::*;
use crate::services::weight_batches::PlaintextBatch;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use rusqlite::Connection;
use sequent_core::ballot::{
    Contest, ContestEncryptionPolicy, DecodedBallotsInclusionPolicy, ElectionPresentation,
    StringifiedPeriodDates,
};
use sequent_core::ballot_codec::PlaintextCodec;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::area_tree::TreeNodeArea;
use sequent_core::services::s3;
use sequent_core::services::translations::{Alias, Name};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::signatures::ecies_encrypt::EciesKeyPair;
use sequent_core::sqlite::area::create_area_sqlite;
use sequent_core::sqlite::area_contest::create_area_contest_sqlite;
use sequent_core::sqlite::candidate::{create_candidate_sqlite, import_candidate_sqlite};
use sequent_core::sqlite::contests::create_contest_sqlite;
use sequent_core::sqlite::election::create_election_sqlite;
use sequent_core::sqlite::election_event::create_election_event_sqlite;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::ceremonies::{TallySessionResolution, TallySessionResolutionData};
use sequent_core::types::hasura::core::{
    Area, Election, ElectionEvent, TallySession, TallySessionConfiguration, TallySheet,
};
use sequent_core::types::participation::VotesByChannel;
use sequent_core::types::scheduled_event::ScheduledEvent;
use sequent_core::types::templates::{PrintToPdfOptionsLocal, ReportExtraConfig, SendTemplateBody};
pub use sequent_core::util::date_time::get_date_and_time;
use sequent_core::util::temp_path::get_public_assets_path_env_var;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use strand::{backend::ristretto::RistrettoCtx, context::Ctx};
use tempfile::{NamedTempFile, TempDir, TempPath};
use tokio::runtime::Handle;
use tokio::task;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;
use velvet::cli::state::State;
use velvet::cli::CliRun;
use velvet::config::ballot_images_config::PipeConfigBallotImages;
use velvet::config::generate_reports::PipeConfigGenerateReports;
use velvet::pipes::generate_db::{PipeConfigGenerateDatabase, DATABASE_FILENAME};
use velvet::pipes::pipe_inputs::{batch_file_name, AreaConfig, BALLOTS_FILE};
use velvet::pipes::pipe_inputs::{
    DEFAULT_DIR_BALLOTS, DEFAULT_DIR_CONFIGS, DEFAULT_DIR_DATABASE, DEFAULT_DIR_TALLY_SHEETS,
};
use velvet::pipes::pipe_name::PipeName;
use velvet::pipes::shared_ballot_styles::{SharedBallotStyles, SortedKeys};

#[derive(Debug, Clone)]
pub struct AreaContestDataType {
    /// The area's decrypted ballots, one entry per weight batch it posted.
    /// Every policy but voter-weighted voting has a single batch counted once.
    pub plaintext_batches: Vec<PlaintextBatch>,
    /// Shared with every other area-contest whose ballot style has an equal
    /// copy of the contest, rather than copied into each.
    pub contest: Arc<Contest>,
    /// Shared with every other area-contest of the same ballot style: an
    /// election with tens of thousands of areas would otherwise hold one copy
    /// of the style, with all its contests, per area-contest. The style
    /// itself shares its election-level fields and contests with the other
    /// styles that have equal ones.
    pub ballot_style: Arc<TallyBallotStyle>,
    pub eligible_voters: u64,
    /// Shared with every other area-contest of the same area.
    pub area: Arc<Area>,
    pub auditable_votes: u64,
    pub votes_by_channel: Option<VotesByChannel>,
}

#[instrument(skip_all)]
fn decode_plaintexts_to_biguints(
    plaintexts: &Vec<<RistrettoCtx as Ctx>::P>,
    contest: &Contest,
) -> Vec<String> {
    use velvet::pipes::pipe_inputs::MALFORMED_PLAINTEXT_LINE;

    let mut malformed_count = 0usize;
    let lines = plaintexts
        .iter()
        .map(
            |plaintext| match contest.decode_plaintext_contest_to_biguint(plaintext) {
                Ok(biguint) => biguint.to_str_radix(10),
                Err(_) => {
                    malformed_count += 1;
                    MALFORMED_PLAINTEXT_LINE.to_string()
                }
            },
        )
        .collect();

    if malformed_count > 0 {
        warn!(
            "{malformed_count} plaintexts of contest {} do not decode and are counted as invalid ballots",
            contest.id
        );
    }

    lines
}

/// The ballots files to write for one area contest, as `(multiplier, ballots)`
/// in multiplier order. The batch counted once comes first and is always
/// present, even when empty, which is all an unweighted area ever has.
fn ballot_batches_to_biguints(
    plaintext_batches: &[PlaintextBatch],
    contest: &Contest,
) -> Vec<(u64, Vec<String>)> {
    let mut batches: BTreeMap<u64, Vec<String>> = BTreeMap::from([(1, vec![])]);
    for batch in plaintext_batches {
        batches
            .entry(batch.multiplier)
            .or_default()
            .extend(decode_plaintexts_to_biguints(&batch.plaintexts, contest));
    }
    batches.into_iter().collect()
}

/// Writes one area-contest's ballots files, area config and tally sheets.
/// The contest config is shared by every area of the contest and is written
/// separately, once, by `write_contest_config`.
#[instrument(skip_all, err)]
pub fn prepare_tally_for_area_contest(
    base_tempdir: &Path,
    area_contest: &AreaContestDataType,
    tally_sheets: &HashMap<(String, String), Vec<TallySheet>>,
    contest_encryption_policy: &ContestEncryptionPolicy,
) -> Result<()> {
    let area_id = &area_contest.area.id;
    let contest_id = &area_contest.contest.id;
    let relevant_sheets: &[TallySheet] = tally_sheets
        .get(&(area_id.clone(), contest_id.clone()))
        .map(|sheets| sheets.as_slice())
        .unwrap_or_default();
    let election_id = &area_contest.contest.election_id;

    // One file per weight batch, so that velvet counts each ballot by its
    // batch's multiplier instead of reading it that many times.
    let ballot_batches =
        ballot_batches_to_biguints(&area_contest.plaintext_batches, &area_contest.contest);

    let velvet_input_dir = base_tempdir.join("input");

    //// create ballots
    let ballots_path = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_BALLOTS}/election__{election_id}/contest__{contest_id}/area__{area_id}"
    ));
    fs::create_dir_all(&ballots_path)?;

    if ContestEncryptionPolicy::SINGLE_CONTEST == *contest_encryption_policy {
        for (multiplier, biguit_ballots) in &ballot_batches {
            let csv_ballots_path = ballots_path.join(batch_file_name(BALLOTS_FILE, *multiplier));
            let mut csv_ballots_file = File::create(&csv_ballots_path)?;
            let buffer = biguit_ballots.join("\n").into_bytes();

            csv_ballots_file.write_all(&buffer)?;
        }
    } else if ContestEncryptionPolicy::MULTIPLE_CONTESTS == *contest_encryption_policy {
        // For multiple contests, we store ballots in a more aggregated location
        let election_ballots_path = velvet_input_dir.join(format!(
            "{DEFAULT_DIR_BALLOTS}/election__{election_id}/area__{area_id}"
        ));

        fs::create_dir_all(&election_ballots_path)?;
        for (multiplier, biguit_ballots) in &ballot_batches {
            let csv_ballots_path =
                election_ballots_path.join(batch_file_name(BALLOTS_FILE, *multiplier));
            let buffer = biguit_ballots.join("\n").into_bytes();

            // Use OpenOptions to append if file exists, create if not
            // FIXME: This fails here https://github.com/sequentech/step/blob/199d13b20d29bf1ea2bffbbc34fadd6fb35dbf1b/packages/sequent-core/src/ballot_codec/multi_ballot.rs#L687
            let mut csv_ballots_file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&csv_ballots_path)?;

            csv_ballots_file.write_all(&buffer)?;
        }
    }

    //// create area folder
    let area_path: PathBuf = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_CONFIGS}/election__{election_id}/contest__{contest_id}/area__{area_id}"
    ));
    fs::create_dir_all(&area_path)?;
    // create area config
    let area_config_path: PathBuf = area_path.join("area-config.json");

    // Nobody votes in an acclaimed contest, so it reports no participation at
    // all. Reporting the electorate here would print it as a 0% turnout
    // contest, and the per-channel counts of the surrounding election would
    // not add up to its (zero) participation total, which the tally rejects.
    let is_acclaimed = area_contest.contest.is_acclaimed();

    let area_config = AreaConfig {
        id: parse_uuid_v4(area_id)?,
        name: area_contest.area.name.clone().unwrap_or("".into()),
        tenant_id: parse_uuid_v4(&area_contest.contest.tenant_id)?,
        election_event_id: parse_uuid_v4(&area_contest.contest.election_event_id)?,
        election_id: parse_uuid_v4(election_id)?,
        census: if is_acclaimed {
            0
        } else {
            area_contest.eligible_voters as u64
        },
        auditable_votes: if is_acclaimed {
            0
        } else {
            area_contest.auditable_votes as u64
        },
        votes_by_channel: if is_acclaimed {
            None
        } else {
            area_contest.votes_by_channel.clone()
        },
        parent_id: area_contest
            .area
            .parent_id
            .as_deref()
            .map(parse_uuid_v4)
            .transpose()?,
    };
    let mut area_config_file = fs::File::create(area_config_path)?;
    writeln!(area_config_file, "{}", serde_json::to_string(&area_config)?)?;

    //// create tally sheets files
    // An acclaimed contest reports no votes from any channel, so a tally
    // sheet left over for it is not counted.
    if !is_acclaimed {
        for tally_sheet in relevant_sheets {
            let Some(content) = tally_sheet.content.as_ref() else {
                continue;
            };
            //// create tally sheets folder
            let tally_sheet_path: PathBuf = velvet_input_dir.join(format!(
                "{DEFAULT_DIR_TALLY_SHEETS}/election__{}/contest__{}/area__{}/tally_sheet__{}",
                election_id, content.contest_id, content.area_id, tally_sheet.id
            ));
            fs::create_dir_all(&tally_sheet_path)?;
            let tally_sheet_file_path: PathBuf = tally_sheet_path.join("tally-sheet.json");
            let mut tally_sheet_file = fs::File::create(tally_sheet_file_path)?;
            writeln!(tally_sheet_file, "{}", serde_json::to_string(&tally_sheet)?)?;
        }
    }

    Ok(())
}

/// Writes a contest's `contest-config.json`, with its tie resolutions
/// injected. Its folder is created by `prepare_tally_for_area_contest`.
#[instrument(skip_all, err)]
pub fn write_contest_config(
    base_tempdir: &Path,
    contest: &Contest,
    contest_tie_resolutions: Option<&Vec<TallySessionResolutionData>>,
) -> Result<()> {
    let contest_config_path: PathBuf = base_tempdir.join("input").join(format!(
        "{DEFAULT_DIR_CONFIGS}/election__{}/contest__{}/contest-config.json",
        contest.election_id, contest.id
    ));

    // Prepare contest data, potentially injecting tie resolution
    let mut contest = contest.clone();
    let empty_resolutions = vec![];
    Contest::insert_tie_resolutions(
        &mut contest,
        contest_tie_resolutions.unwrap_or(&empty_resolutions),
    )?;

    let mut contest_config_file = BufWriter::new(fs::File::create(contest_config_path)?);
    serde_json::to_writer(&mut contest_config_file, &contest)?;
    writeln!(contest_config_file)?;
    contest_config_file.flush()?;
    Ok(())
}

/// Writes velvet's per-area-contest inputs: ballots, area configs and tally
/// sheets for every area-contest, and one config per contest.
///
/// A contest has an area-contest per area it runs in, and its config used to
/// be rewritten for each of them. It is now written once, from the contest's
/// last area-contest, which is the copy the repeated writes left behind.
#[instrument(skip_all, err)]
pub fn prepare_tally_inputs(
    base_tempdir: &Path,
    area_contests: &[AreaContestDataType],
    tally_sheets: &Vec<TallySheet>,
    tally_session: &TallySession,
    tie_resolutions: &HashMap<String, Vec<TallySessionResolutionData>>,
) -> Result<()> {
    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    // map<(area_id,contest_id), tally_sheet>
    let tally_sheet_map = create_tally_sheets_map(tally_sheets);
    let last_area_contest_of_contest: HashMap<(&str, &str), usize> = area_contests
        .iter()
        .enumerate()
        .map(|(index, area_contest)| {
            (
                (
                    area_contest.contest.election_id.as_str(),
                    area_contest.contest.id.as_str(),
                ),
                index,
            )
        })
        .collect();
    for (index, area_contest) in area_contests.iter().enumerate() {
        prepare_tally_for_area_contest(
            base_tempdir,
            area_contest,
            &tally_sheet_map,
            &contest_encryption_policy,
        )?;
        let contest = &area_contest.contest;
        if last_area_contest_of_contest.get(&(contest.election_id.as_str(), contest.id.as_str()))
            == Some(&index)
        {
            write_contest_config(base_tempdir, contest, tie_resolutions.get(&contest.id))?;
        }
    }
    Ok(())
}

/// The ballot styles of one election, as its `election-config.json` lists
/// them.
#[derive(Debug, Clone)]
pub struct ElectionBallotStyles {
    pub election_id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    /// One per distinct ballot style id, in the order the area-contests first
    /// name them.
    pub ballot_styles: Vec<Arc<TallyBallotStyle>>,
}

/// Groups the area-contests' ballot styles by election, in the order each
/// election first appears, keeping each ballot style once.
///
/// The config used to list a ballot style once per area-contest, so several
/// times per area. Velvet looks a ballot style up by area id and takes the
/// first match, and the first copy of each style keeps its position relative
/// to every other style, so every lookup finds the same style as before.
pub fn collect_election_ballot_styles(
    area_contests: &[AreaContestDataType],
) -> Vec<ElectionBallotStyles> {
    let mut elections: Vec<ElectionBallotStyles> = vec![];
    let mut election_index: HashMap<&str, usize> = HashMap::new();
    let mut seen_styles: HashSet<(&str, &str)> = HashSet::new();
    for area_contest in area_contests {
        let election_id = area_contest.contest.election_id.as_str();
        let index = *election_index.entry(election_id).or_insert_with(|| {
            elections.push(ElectionBallotStyles {
                election_id: election_id.to_string(),
                tenant_id: area_contest.contest.tenant_id.clone(),
                election_event_id: area_contest.contest.election_event_id.clone(),
                ballot_styles: vec![],
            });
            elections.len() - 1
        });
        if seen_styles.insert((election_id, area_contest.ballot_style.id.as_str())) {
            elections[index]
                .ballot_styles
                .push(Arc::clone(&area_contest.ballot_style));
        }
    }
    elections
}

/// Serializes as velvet's `ElectionConfig` (same fields, same order), but
/// borrows the areas instead of holding a deep copy. The ballot styles are
/// written in velvet's shared form, each distinct shared part once: with tens
/// of thousands of areas a copy per area is gigabytes. The fields that hold
/// hash maps are written with their keys sorted, so that the same input gives
/// the same bytes. A test compares the content with an owned
/// `ElectionConfig`, so a field added there and not here fails it.
#[derive(Serialize)]
struct ElectionConfigRef<'a> {
    id: Uuid,
    name: String,
    alias: String,
    description: String,
    annotations: SortedKeys<'a, HashMap<String, String>>,
    election_event_annotations: SortedKeys<'a, HashMap<String, String>>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    census: u64,
    total_votes: u64,
    ballot_styles: SharedBallotStyles,
    areas: &'a [TreeNodeArea],
    dates: SortedKeys<'a, Option<StringifiedPeriodDates>>,
    presentation: SortedKeys<'a, Option<ElectionPresentation>>,
}

/// The ballot styles of an election in the order the config lists them: by
/// area id. The area-contests, and with them the styles, come in the order
/// the database returns them, which changes between runs. The sort is stable,
/// so an area with several styles keeps them in their relative order and
/// velvet, which takes the first style of an area, finds the same one.
fn config_ordered_ballot_styles(
    ballot_styles: &[Arc<TallyBallotStyle>],
) -> Vec<&Arc<TallyBallotStyle>> {
    let mut ordered: Vec<&Arc<TallyBallotStyle>> = ballot_styles.iter().collect();
    ordered.sort_by(|left, right| left.area_id.cmp(&right.area_id));
    ordered
}

/// Velvet's shared form of the ballot styles, as it is built from the whole
/// styles, built from their parts without copying a whole style. The styles
/// are listed by area id, and the contests in the order the styles first
/// name them.
fn shared_ballot_styles(ballot_styles: &[Arc<TallyBallotStyle>]) -> SharedBallotStyles {
    let mut shared = SharedBallotStyles::new();
    for ballot_style in config_ordered_ballot_styles(ballot_styles) {
        ballot_style.push_to(&mut shared);
    }
    shared
}

#[instrument(skip_all, err)]
pub fn create_election_configs_blocking(
    base_tempdir: &Path,
    election_ballot_styles: Vec<ElectionBallotStyles>,
    cast_votes_count: &[ElectionCastVotes],
    scheduled_events: &Vec<ScheduledEvent>,
    elections_single_map: &HashMap<String, Election>,
    areas: &[TreeNodeArea],
    default_lang: &str,
    election_event: &ElectionEvent,
) -> Result<()> {
    let election_event_annotations: HashMap<String, String> = election_event
        .annotations
        .clone()
        .map(|annotations| deserialize_value(annotations).unwrap_or(Default::default()))
        .unwrap_or(Default::default());
    let default_lang = default_lang.to_string();

    event!(
        Level::INFO,
        "writing election configs for n elements {}",
        election_ballot_styles.len()
    );
    // One election config at a time: each is written and dropped before the
    // next is built.
    for election_styles in election_ballot_styles {
        let election_id = &election_styles.election_id;
        let election_opt = elections_single_map.get(election_id);

        // TODO: Refactor to just extract some Election Config with no subitems
        let election_name_opt = election_opt.map(|election| election.get_name(&default_lang));
        let election_alias_otp = election_opt.and_then(|e| e.get_alias(&default_lang));

        let election_description = election_opt
            .map(|election| election.description.clone().unwrap_or("".to_string()))
            .unwrap_or("".to_string());

        let election_annotations: HashMap<String, String> = election_opt
            .map(|election| {
                election
                    .annotations
                    .clone()
                    .map(|annotations| deserialize_value(annotations).unwrap_or(Default::default()))
                    .unwrap_or(Default::default())
            })
            .unwrap_or(Default::default());

        let election_presentation =
            election_opt.map(|election| election.get_presentation().unwrap_or_default());

        let election_cast_votes_count = cast_votes_count
            .iter()
            .find(|data| &data.election_id == election_id);

        let election_dates = if let Some(election) = election_opt {
            Some(
                get_election_dates(&election, &scheduled_events)
                    .map_err(|e| anyhow::anyhow!("Error getting election dates {e}"))?,
            )
        } else {
            None
        };

        let election = ElectionConfigRef {
            id: parse_uuid_v4(election_id)?,
            name: election_name_opt.unwrap_or("".to_string()),
            alias: election_alias_otp.unwrap_or("".to_string()),
            description: election_description,
            annotations: SortedKeys(&election_annotations),
            election_event_annotations: SortedKeys(&election_event_annotations),
            dates: SortedKeys(&election_dates),
            tenant_id: parse_uuid_v4(&election_styles.tenant_id)?,
            election_event_id: parse_uuid_v4(&election_styles.election_event_id)?,
            census: election_cast_votes_count
                .map(|data| data.census as u64)
                .unwrap_or(0),
            total_votes: election_cast_votes_count
                .map(|data| data.cast_votes as u64)
                .unwrap_or(0),
            ballot_styles: shared_ballot_styles(&election_styles.ballot_styles),
            areas,
            presentation: SortedKeys(&election_presentation),
        };

        let election_config_path: PathBuf = base_tempdir.join(format!(
            "input/default/configs/election__{election_id}/election-config.json"
        ));
        let mut election_config_file = BufWriter::new(fs::File::create(election_config_path)?);
        serde_json::to_writer(&mut election_config_file, &election)?;
        writeln!(election_config_file)?;
        election_config_file.flush()?;
    }
    event!(Level::INFO, "Finished writing election configs");

    Ok(())
}

/// Runs `work`, which reads and writes the tally's folder, on a blocking
/// thread. The work can't be interrupted: when the run is stopped (it lost its
/// lock) it goes on until it ends. It holds the folder until then, so that the
/// folder is removed after the last file is written, not under the work.
async fn run_in_tally_folder<F, R>(tally_folder: &Arc<TempDir>, work: F) -> Result<R>
where
    F: FnOnce(&Path) -> R + Send + 'static,
    R: Send + 'static,
{
    let tally_folder = Arc::clone(tally_folder);
    spawn_cpu_bound(move || work(tally_folder.path())).await
}

#[instrument(skip_all, err)]
pub async fn create_election_configs(
    tally_folder: &Arc<TempDir>,
    area_contests: &[AreaContestDataType],
    cast_votes_count: &[ElectionCastVotes],
    basic_areas: Vec<TreeNodeArea>,
    election_event: &ElectionEvent,
) -> Result<()> {
    // aggregate all ballot styles for each election
    event!(
        Level::WARN,
        "area_contest_plaintexts len {}",
        area_contests.len()
    );

    let Some(first_area_contest) = area_contests.first() else {
        return Ok(());
    };
    let tenant_id = &first_area_contest.contest.tenant_id;
    let election_event_id = &first_area_contest.contest.election_event_id;

    // Note: for some reason this is needed, if we reuse the existing transaction, we get:
    // AMQP error "IO error: Connection reset by peer (os error 104)"
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring hasura connection pool")?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;

    let default_language: String = election_event.get_default_language();
    let elections = export_elections(&hasura_transaction, tenant_id, election_event_id).await?;

    let elections_single_map: HashMap<String, Election> = elections
        .into_iter()
        .map(|election| (election.id.clone(), election))
        .collect();
    // Only shared handles to the ballot styles cross into the blocking task,
    // not a copy of the area-contests and their ballots.
    let election_ballot_styles = collect_election_ballot_styles(area_contests);
    let cast_votes_count = cast_votes_count.to_vec();

    // Fetch election event data
    let scheduled_events = find_scheduled_event_by_election_event_id(
        &hasura_transaction,
        tenant_id,
        election_event_id,
    )
    .await
    .map_err(|e| anyhow!("Error getting scheduled event by election event_id: {e:?}"))?;

    let event = election_event.clone();

    run_in_tally_folder(tally_folder, move |base_tempdir| {
        create_election_configs_blocking(
            base_tempdir,
            election_ballot_styles,
            &cast_votes_count,
            &scheduled_events,
            &elections_single_map,
            &basic_areas,
            &default_language,
            &event,
        )
    })
    .await?
}

#[instrument(err)]
pub fn generate_initial_state(base_tally_path: &PathBuf, pipe_id: &str) -> Result<State> {
    let cli = CliRun {
        stage: "main".to_string(),
        pipe_id: pipe_id.to_string(),
        config: base_tally_path.join("velvet-config.json"),
        input_dir: base_tally_path.join("input"),
        output_dir: base_tally_path.join("output"),
    };

    let config = cli.validate()?;

    State::new(&cli, &config).map_err(|err| anyhow!("{}", err))
}

#[instrument(err)]
pub async fn call_velvet(tally_folder: &Arc<TempDir>, pipe_id: &str) -> Result<State> {
    let base_tally_path = tally_folder.path().to_path_buf();
    let mut state_opt = Some(generate_initial_state(&base_tally_path, pipe_id)?);

    // Use a loop to handle state processing
    loop {
        // Extract the next stage, or return an error if not found
        let next_stage = {
            let state_ref = state_opt
                .as_ref()
                .ok_or_else(|| anyhow!("State should not be None during processing"))?;

            if let Some(stage) = state_ref.get_next() {
                stage.to_string()
            } else {
                break; // Exit loop if no next stage is found
            }
        };

        event!(Level::INFO, "Exec {}", next_stage);

        // The pipes' parallel loops run on their own pool, so a long tally
        // never starves other users of the global rayon pool.
        let pool = tally_pipe_pool()?;

        // The step takes the state and gives it back.
        let mut state = state_opt
            .take()
            .ok_or_else(|| anyhow!("Failed to take state for execution"))?;
        let (new_state, result) = run_in_tally_folder(tally_folder, move |_| {
            let result = pool.install(|| state.exec_next());
            (state, result)
        })
        .await?;
        result?; // Check the result of exec_next()
        state_opt = Some(new_state); // Restore state for the next iteration
    }

    state_opt.ok_or_else(|| anyhow!("State unexpectedly None at the end of processing"))
}

#[derive(Debug, Serialize, Clone)]
struct VelvetTemplateData {
    pub title: String,
    pub file_logo: String,
    pub file_qrcode_lib: String,
}

#[instrument(skip_all, err)]
pub async fn build_ballot_images_pipe_config(
    tally_session: &TallySession,
    hasura_transaction: &Transaction<'_>,
    minio_endpoint_base: String,
    public_asset_path: String,
) -> Result<PipeConfigBallotImages> {
    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;

    let ballot_images_renderer = BallotImagesTemplate::new(ReportOrigins {
        tenant_id: tenant_id.to_string(),
        election_event_id: election_event_id.to_string(),
        election_id: None,
        template_alias: None,
        voter_id: None,
        report_origin: ReportOriginatedFrom::ExportFunction,
        executer_username: None,
        tally_session_id: None,
    });

    let (user_tpl_document, ext_cfg, _) = ballot_images_renderer
        .user_tpl_and_extra_cfg_provider(hasura_transaction)
        .await
        .map_err(|e| anyhow!("Error providing the user template and extra config: {e:?}"))?;

    let ballot_imagest_system_template = ballot_images_renderer
        .get_system_template()
        .await
        .map_err(|e| anyhow!("Error getting the system template: {e:?}"))?;

    let ballot_images_extra_data = VelvetTemplateData {
        title: VELVET_BALLOT_IMAGES_TEMPLATE_TITLE.to_string(),
        file_logo: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_LOGO_IMG
        ),
        file_qrcode_lib: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_QRCODE_LIB
        ),
    };

    let acm_key = get_acm_key_pair(hasura_transaction, &tenant_id, &election_event_id).await?;

    let ballot_images_pipe_config = PipeConfigBallotImages {
        template: user_tpl_document,
        system_template: ballot_imagest_system_template,
        extra_data: serde_json::to_value(ballot_images_extra_data)?,
        enable_pdfs: true,
        pdf_options: Some(ext_cfg.pdf_options),
        report_options: Some(ext_cfg.report_options),
        execution_annotations: None,
        acm_key: Some(acm_key),
    };
    Ok(ballot_images_pipe_config)
}

async fn build_reports_pipe_config(
    tally_session: &TallySession,
    election_event: &ElectionEvent,
    minio_endpoint_base: String,
    public_asset_path: String,
    report_content_template: Option<String>,
    report_system_template: String,
    pdf_options: Option<PrintToPdfOptionsLocal>,
    tally_type: TallyType,
) -> Result<PipeConfigGenerateReports> {
    let extra_data = VelvetTemplateData {
        title: String::new(),
        file_logo: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_LOGO_IMG
        ),
        file_qrcode_lib: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_QRCODE_LIB
        ),
    };

    let tally_annotations_js = tally_session
        .annotations
        .clone()
        .ok_or_else(|| anyhow!("Missing tally session annotations"))?;

    // Don't deserialize to Annotations type since it may contain non-string fields like tie_break
    // Just access the executer_username field directly
    let tally_executer_username = tally_annotations_js
        .get("executer_username")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let report_hash = get_report_hash(&tally_type.to_string()).await?;

    let execution_annotations = HashMap::from([
        ("date_printed".to_string(), get_date_and_time()),
        ("app_hash".to_string(), get_app_hash()),
        ("app_version".to_string(), get_app_version()),
        ("report_hash".to_string(), report_hash),
        ("executer_username".to_string(), tally_executer_username),
    ]);

    Ok(PipeConfigGenerateReports {
        enable_pdfs: false,
        report_content_template,
        execution_annotations,
        system_template: report_system_template,
        pdf_options,
        extra_data: serde_json::to_value(extra_data)?,
        tally_type: tally_type.clone(),
        tally_session_configuration: tally_session.configuration.clone(),
        number_format_policy: get_number_format_policy(election_event),
        tally_reports_policy: tally_session
            .configuration
            .as_ref()
            .and_then(|configuration| configuration.tally_reports_policy.clone()),
    })
}

#[instrument(skip_all, err)]
pub async fn create_config_file(
    base_tally_path: PathBuf,
    report_content_template: Option<String>,
    report_system_template: String,
    pdf_options: Option<PrintToPdfOptionsLocal>,
    election_event: &ElectionEvent,
    tally_session: &TallySession,
    tally_type: TallyType,
) -> Result<()> {
    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    let decoded_ballots_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_decoded_ballots_policy();
    let public_asset_path = get_public_assets_path_env_var()?;

    let minio_endpoint_base = s3::get_minio_url()?;

    let gen_report_pipe_config = build_reports_pipe_config(
        &tally_session,
        election_event,
        minio_endpoint_base,
        public_asset_path,
        report_content_template,
        report_system_template,
        pdf_options,
        tally_type,
    )
    .await?;

    let gen_db_pipe_config = PipeConfigGenerateDatabase {
        include_decoded_ballots: decoded_ballots_policy == DecodedBallotsInclusionPolicy::INCLUDED,
        tenant_id: tally_session.tenant_id.clone(),
        election_event_id: tally_session.election_event_id.clone(),
        database_filename: DATABASE_FILENAME.to_string(),
    };

    info!("FFF enable pdfs: {}", gen_report_pipe_config.enable_pdfs);

    let stages_def = {
        let mut map = HashMap::new();
        map.insert(
            "main".to_string(),
            velvet::config::Stage {
                pipeline: vec![
                    velvet::config::PipeConfig {
                        id: "decode-ballots".to_string(),
                        pipe: match contest_encryption_policy {
                            ContestEncryptionPolicy::MULTIPLE_CONTESTS => PipeName::DecodeMCBallots,
                            ContestEncryptionPolicy::SINGLE_CONTEST => PipeName::DecodeBallots,
                        },
                        config: Some(serde_json::Value::Null),
                    },
                    velvet::config::PipeConfig {
                        id: "do-tally".to_string(),
                        pipe: PipeName::DoTally,
                        config: Some(serde_json::Value::Null),
                    },
                    velvet::config::PipeConfig {
                        id: "mark-winners".to_string(),
                        pipe: PipeName::MarkWinners,
                        config: Some(serde_json::Value::Null),
                    },
                    velvet::config::PipeConfig {
                        id: "gen-report".to_string(),
                        pipe: PipeName::GenerateReports,
                        config: Some(serde_json::to_value(gen_report_pipe_config)?),
                    },
                    velvet::config::PipeConfig {
                        id: "gen-db".to_string(),
                        pipe: PipeName::GenerateDatabase,
                        config: Some(serde_json::to_value(gen_db_pipe_config)?),
                    },
                ],
            },
        );
        map
    };

    let stages = velvet::config::Stages {
        order: vec!["main".to_string()],
        stages_def,
    };

    let velvet_config = velvet::config::Config {
        version: "0.0.0".to_string(),
        stages,
    };

    let config_path = base_tally_path.join("velvet-config.json");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(&config_path)?;

    writeln!(file, "{}", serde_json::to_string(&velvet_config)?)?;

    Ok(())
}

#[instrument(skip_all, err)]
async fn populate_sqlite_election_event_data(
    base_tempdir: &Path,
    hasura_transaction: &Transaction<'_>,
    tally_session: &TallySession,
    event_areas: &[Area],
) -> Result<String> {
    let document_id = Uuid::new_v4().to_string();
    let velvet_input_dir = base_tempdir.join("input");

    let base_database_path = velvet_input_dir.join(format!("{DEFAULT_DIR_DATABASE}/"));
    let database_path = base_database_path.join(format!("results.db"));

    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;
    let election_ids = tally_session.election_ids.clone();
    let areas_ids = tally_session.area_ids.clone();

    let database_path_ref = &database_path;

    task::block_in_place(move || -> anyhow::Result<()> {
        Handle::current().block_on(async move {
            // Make sure the directory exists
            fs::create_dir_all(&base_database_path)?;

            let mut sqlite_connection = Connection::open(database_path_ref)?;
            let sqlite_transaction = sqlite_connection.transaction()?;

            let election_event =
                get_election_event_by_id(hasura_transaction, tenant_id, election_event_id)
                    .await
                    .context("Failed to get election event by ID")?;
            create_election_event_sqlite(&sqlite_transaction, election_event)
                .await
                .context("Failed to create election event table")?;

            let elections = match election_ids.clone() {
                Some(ids) => {
                    get_elections_by_ids(hasura_transaction, tenant_id, election_event_id, &ids)
                        .await
                }
                None => get_elections(hasura_transaction, tenant_id, election_event_id).await,
            }
            .context("Failed to get elections")?;

            create_election_sqlite(&sqlite_transaction, elections)
                .await
                .context("Failed to create election table")?;

            let contests = match election_ids {
                Some(ids) => get_contest_by_election_ids(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &ids,
                )
                .await
                .context("Failed to export contests")?,
                None => export_contests(hasura_transaction, tenant_id, election_event_id)
                    .await
                    .context("Failed to export contests")?,
            };

            create_contest_sqlite(&sqlite_transaction, contests.clone())
                .await
                .context("Failed to create contest table")?;

            let contests_ids: Vec<String> = contests.iter().map(|c| c.id.clone()).collect();

            // TODO Create csv with candidates

            create_candidate_sqlite(&sqlite_transaction)
                .await
                .context("Failed to create candidate table")?;

            let contests_csv_temp = NamedTempFile::new()
                .context("Failed to create temporary file for candidates csv")?;

            let contests_csv = contests_csv_temp.path();

            export_candidate_csv(
                hasura_transaction,
                contests_csv,
                &contests_ids,
                tenant_id,
                election_event_id,
            )
            .await
            .context("Failed exporting candidates to csv")?;

            import_candidate_sqlite(&sqlite_transaction, contests_csv)
                .await
                .context("Failed importing candidates to sqlite database")?;

            let areas = match areas_ids.clone() {
                Some(ids) => {
                    get_areas_by_ids(hasura_transaction, tenant_id, election_event_id, &ids)
                        .await
                        .context("Failed to get event areas by IDs")?
                }
                // Every area of the event, which the run has already read.
                None => event_areas.to_vec(),
            };

            create_area_sqlite(&sqlite_transaction, areas)
                .await
                .context("Failed to create area table")?;

            let area_contests = match areas_ids {
                Some(ids) => get_area_contests_by_area_contest_ids(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &ids,
                    &contests_ids,
                )
                .await
                .context("Failed to get areas contestby IDs")?,
                None => export_area_contests(hasura_transaction, tenant_id, election_event_id)
                    .await
                    .context("Failed to export area contests")?,
            };

            create_area_contest_sqlite(
                &sqlite_transaction,
                tenant_id,
                election_event_id,
                area_contests,
            )
            .await
            .context("Failed to create area contest table")?;

            sqlite_transaction.commit()?;
            Ok(())
        })
    })?;

    Ok(document_id)
}

#[instrument(skip_all, err)]
pub async fn run_velvet_tally(
    tally_folder: &Arc<TempDir>,
    area_contests: &Vec<AreaContestDataType>,
    cast_votes_count: &Vec<ElectionCastVotes>,
    tally_sheets: &Vec<TallySheet>,
    report_content_template: Option<String>,
    report_system_template: String,
    pdf_options: Option<PrintToPdfOptionsLocal>,
    areas: &Vec<Area>,
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
    tally_session: &TallySession,
    tally_type: TallyType,
    tie_resolutions: HashMap<String, Vec<TallySessionResolutionData>>,
) -> Result<State> {
    let basic_areas: Vec<TreeNodeArea> = areas.iter().map(|area| area.into()).collect();
    let base_tally_path = tally_folder.path();
    prepare_tally_inputs(
        base_tally_path,
        area_contests,
        tally_sheets,
        tally_session,
        &tie_resolutions,
    )?;
    create_election_configs(
        tally_folder,
        area_contests,
        cast_votes_count,
        basic_areas,
        election_event,
    )
    .await?;

    let database_document_id = populate_sqlite_election_event_data(
        base_tally_path,
        hasura_transaction,
        tally_session,
        areas,
    )
    .await?;

    create_config_file(
        base_tally_path.to_path_buf(),
        report_content_template,
        report_system_template,
        pdf_options,
        election_event,
        tally_session,
        tally_type,
    )
    .await?;
    call_velvet(tally_folder, "decode-ballots").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::weight_batches::weight_batch_offsets;
    use sequent_core::ballot::BallotStyle;
    use sequent_core::ballot::VotingStatusChannel;
    use sequent_core::ballot_codec::multi_ballot::{BallotChoices, ContestChoices};
    use sequent_core::ballot_codec::vec::encode_vec_to_array;
    use sequent_core::plaintext::{DecodedVoteChoice, DecodedVoteContest};
    use sequent_core::types::ceremonies::CountingAlgType;
    use sequent_core::types::keycloak::{weight_bit_multiplier, VOTE_WEIGHT_BATCHES};
    use sequent_core::types::number_format::NumberFormatPolicy;
    use std::collections::BTreeMap;
    use velvet::config::{Config, PipeConfig, Stage, Stages};
    use velvet::fixtures::ballot_styles::get_ballot_style_1;
    use velvet::pipes::pipe_inputs::{ElectionConfig, MALFORMED_PLAINTEXT_LINE};
    use velvet::pipes::pipe_name::PipeNameOutputDir;
    use walkdir::WalkDir;

    /// A run that loses its lock is stopped while one of its steps may still
    /// be writing to the tally's folder.
    #[tokio::test]
    async fn a_stopped_run_leaves_no_tally_folder_behind() {
        let tally_folder = Arc::new(tempfile::tempdir().unwrap());
        let path = tally_folder.path().to_path_buf();
        let (started, step_started) = tokio::sync::oneshot::channel();
        let (stopped, run_stopped) = std::sync::mpsc::channel();
        let (written, step_written) = tokio::sync::oneshot::channel();
        let run = tokio::spawn(async move {
            run_in_tally_folder(&tally_folder, move |folder| {
                started.send(()).unwrap();
                run_stopped.recv().unwrap();
                let output = folder.join("output");
                fs::create_dir_all(&output).unwrap();
                fs::write(output.join("ballots.csv"), "a ballot").unwrap();
                written.send(()).unwrap();
            })
            .await
        });
        step_started.await.unwrap();
        run.abort();
        assert!(run.await.unwrap_err().is_cancelled());
        stopped.send(()).unwrap();
        step_written.await.unwrap();

        let removed = async {
            while path.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), removed)
            .await
            .expect("the folder is removed once the step ends");
    }

    #[derive(Clone, Copy)]
    enum Choice {
        Candidate(usize),
        Blank,
        Invalid,
    }

    struct Fixture {
        policy: ContestEncryptionPolicy,
        area: Area,
        contest: Contest,
        ballot_style: BallotStyle,
        election_event: ElectionEvent,
    }

    fn fixture(policy: ContestEncryptionPolicy) -> Fixture {
        let tenant_id = Uuid::new_v4();
        let election_event_id = Uuid::new_v4();
        let election_id = Uuid::new_v4();
        let area_id = Uuid::new_v4();
        let ballot_style =
            get_ballot_style_1(&tenant_id, &election_event_id, &election_id, &area_id);
        let contest = ballot_style.contests[0].clone();
        Fixture {
            policy,
            area: Area {
                id: area_id.to_string(),
                tenant_id: tenant_id.to_string(),
                election_event_id: election_event_id.to_string(),
                created_at: None,
                last_updated_at: None,
                labels: None,
                annotations: None,
                name: Some("Area".to_string()),
                description: None,
                r#type: None,
                parent_id: None,
                presentation: None,
            },
            contest,
            ballot_style,
            election_event: ElectionEvent {
                id: election_event_id.to_string(),
                created_at: None,
                updated_at: None,
                labels: None,
                annotations: None,
                tenant_id: tenant_id.to_string(),
                description: None,
                presentation: None,
                bulletin_board_reference: None,
                is_archived: false,
                voting_channels: None,
                status: None,
                user_boards: None,
                encryption_protocol: "RSA256".to_string(),
                is_audit: None,
                audit_election_event_id: None,
                public_key: None,
                statistics: None,
                external_id: None,
                permission_label: None,
            },
        }
    }

    impl Fixture {
        /// The plaintext a voter's ballot decrypts to.
        fn plaintext(&self, choice: Choice) -> <RistrettoCtx as Ctx>::P {
            let vote = DecodedVoteContest {
                contest_id: self.contest.id.clone(),
                is_explicit_invalid: matches!(choice, Choice::Invalid),
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: self
                    .contest
                    .candidates
                    .iter()
                    .enumerate()
                    .map(|(index, candidate)| DecodedVoteChoice {
                        id: candidate.id.clone(),
                        selected: match choice {
                            Choice::Candidate(chosen) if chosen == index => 0,
                            _ => -1,
                        },
                        write_in_text: None,
                    })
                    .collect(),
            };
            match self.policy {
                ContestEncryptionPolicy::SINGLE_CONTEST => {
                    self.contest.encode_plaintext_contest(&vote).unwrap()
                }
                ContestEncryptionPolicy::MULTIPLE_CONTESTS => BallotChoices::new(
                    false,
                    false,
                    vec![ContestChoices::from_decoded_vote_contest(&vote)],
                    CountingAlgType::PluralityAtLarge,
                )
                .encode_to_30_bytes(&self.ballot_style)
                .unwrap(),
            }
        }

        /// The batches the ballot dump posts for these voters: each ballot in
        /// the batch for every bit its voter's weight sets, as mixed and
        /// decrypted. Voters without a choice abstain.
        fn weight_batches(&self, voters: &[(u64, Option<Choice>)]) -> Vec<PlaintextBatch> {
            let mut batches = vec![Vec::new(); VOTE_WEIGHT_BATCHES as usize];
            for (weight, choice) in voters {
                let Some(choice) = choice else {
                    continue;
                };
                let plaintext = self.plaintext(*choice);
                for bit in weight_batch_offsets(*weight, VOTE_WEIGHT_BATCHES).unwrap() {
                    batches[bit as usize].push(plaintext);
                }
            }
            batches
                .into_iter()
                .enumerate()
                .filter(|(_, plaintexts)| !plaintexts.is_empty())
                .map(|(bit, plaintexts)| PlaintextBatch {
                    multiplier: weight_bit_multiplier(bit as u32).unwrap(),
                    plaintexts,
                })
                .collect()
        }

        /// Runs velvet's decode and tally over these batches, as a tally
        /// session would, and returns every result file it writes by path.
        async fn tally(
            &self,
            plaintext_batches: Vec<PlaintextBatch>,
            cast_weight: u64,
        ) -> BTreeMap<String, serde_json::Value> {
            let tally_folder = Arc::new(tempfile::tempdir().unwrap());
            self.tally_in(&tally_folder, plaintext_batches, cast_weight)
                .await
        }

        /// `tally`, with velvet's input and output in `tally_folder`.
        async fn tally_in(
            &self,
            tally_folder: &Arc<TempDir>,
            plaintext_batches: Vec<PlaintextBatch>,
            cast_weight: u64,
        ) -> BTreeMap<String, serde_json::Value> {
            let base = tally_folder.path();
            let area_contest = AreaContestDataType {
                plaintext_batches,
                contest: Arc::new(self.contest.clone()),
                ballot_style: Arc::new(TallyBallotStyle::from(self.ballot_style.clone())),
                eligible_voters: 8,
                area: Arc::new(self.area.clone()),
                auditable_votes: 0,
                // In the same weighted units as the votes, as the ballot dump
                // records them: the tally refuses a mismatch.
                votes_by_channel: Some(VotesByChannel::from([(
                    VotingStatusChannel::ONLINE.into(),
                    cast_weight,
                )])),
            };
            let tally_session = TallySession {
                id: Uuid::new_v4().to_string(),
                tenant_id: self.area.tenant_id.clone(),
                election_event_id: self.area.election_event_id.clone(),
                created_at: None,
                last_updated_at: None,
                labels: None,
                annotations: None,
                election_ids: None,
                area_ids: None,
                is_execution_completed: false,
                keys_ceremony_id: Uuid::new_v4().to_string(),
                execution_status: None,
                threshold: 1,
                configuration: Some(TallySessionConfiguration {
                    contest_encryption_policy: Some(self.policy.clone()),
                    ..Default::default()
                }),
                tally_type: None,
                permission_label: None,
            };
            let area_contests = vec![area_contest];
            prepare_tally_inputs(
                base,
                &area_contests,
                &vec![],
                &tally_session,
                &HashMap::new(),
            )
            .unwrap();
            create_election_configs_blocking(
                base,
                collect_election_ballot_styles(&area_contests),
                &[],
                &vec![],
                &HashMap::new(),
                &[(&self.area).into()],
                "en",
                &self.election_event,
            )
            .unwrap();
            let decode = match self.policy {
                ContestEncryptionPolicy::SINGLE_CONTEST => PipeName::DecodeBallots,
                ContestEncryptionPolicy::MULTIPLE_CONTESTS => PipeName::DecodeMCBallots,
            };
            let config = Config {
                version: "0.0.0".to_string(),
                stages: Stages {
                    order: vec!["main".to_string()],
                    stages_def: HashMap::from([(
                        "main".to_string(),
                        Stage {
                            pipeline: vec![
                                PipeConfig {
                                    id: "decode-ballots".to_string(),
                                    pipe: decode,
                                    config: Some(serde_json::Value::Null),
                                },
                                PipeConfig {
                                    id: "do-tally".to_string(),
                                    pipe: PipeName::DoTally,
                                    config: Some(serde_json::Value::Null),
                                },
                            ],
                        },
                    )]),
                },
            };
            fs::write(
                base.join("velvet-config.json"),
                serde_json::to_string(&config).unwrap(),
            )
            .unwrap();

            call_velvet(tally_folder, "decode-ballots").await.unwrap();

            let output = base
                .join("output")
                .join(PipeNameOutputDir::DoTally.as_ref());
            WalkDir::new(&output)
                .into_iter()
                .map(|entry| entry.unwrap())
                .filter(|entry| entry.file_type().is_file())
                .map(|entry| {
                    let path = entry.path();
                    let mut result =
                        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
                    sort_candidate_results(&mut result);
                    (
                        path.strip_prefix(&output).unwrap().display().to_string(),
                        result,
                    )
                })
                .collect()
        }

        fn contest_result<'a>(
            &self,
            results: &'a BTreeMap<String, serde_json::Value>,
        ) -> &'a serde_json::Value {
            &results[&format!(
                "election__{}/contest__{}/contest_result.json",
                self.contest.election_id, self.contest.id
            )]
        }
    }

    /// Aggregated results list candidates in hash map order, which differs from
    /// one run to the next whatever the input, so compare them by candidate.
    fn sort_candidate_results(value: &mut serde_json::Value) {
        if let Some(candidates) = value
            .get_mut("candidate_result")
            .and_then(|candidates| candidates.as_array_mut())
        {
            candidates.sort_by_key(|candidate| candidate["candidate"]["id"].to_string());
        }
    }

    /// What the tally fed velvet before batch multipliers reached it: each
    /// batch's plaintexts repeated by its multiplier, in one batch counted once.
    fn expanded(batches: &[PlaintextBatch]) -> Vec<PlaintextBatch> {
        vec![PlaintextBatch {
            multiplier: 1,
            plaintexts: batches
                .iter()
                .flat_map(|batch| {
                    batch.plaintexts.iter().flat_map(move |plaintext| {
                        std::iter::repeat_n(*plaintext, batch.multiplier as usize)
                    })
                })
                .collect(),
        }]
    }

    fn cast_weight(voters: &[(u64, Option<Choice>)]) -> u64 {
        voters
            .iter()
            .filter(|(_, choice)| choice.is_some())
            .map(|(weight, _)| weight)
            .sum()
    }

    fn candidate_total(contest_result: &serde_json::Value, candidate_id: &str) -> u64 {
        contest_result["candidate_result"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["candidate"]["id"] == candidate_id)
            .unwrap()["total_count"]
            .as_u64()
            .unwrap()
    }

    /// The same board data counted both ways must publish byte-identical
    /// results, in every file velvet's tally writes. The first electorate is
    /// the trace from the change that introduced binary batches: weights 1, 1,
    /// 2, 5, 100 and 65536, two of them abstaining, for 108 counted votes.
    #[tokio::test]
    async fn the_batch_layout_tallies_exactly_like_the_expansion_it_replaces() {
        let electorates: Vec<Vec<(u64, Option<Choice>)>> = vec![
            vec![
                (1, Some(Choice::Candidate(0))),
                (1, None),
                (2, Some(Choice::Candidate(1))),
                (5, Some(Choice::Candidate(0))),
                (100, Some(Choice::Candidate(1))),
                (65_536, None),
            ],
            vec![
                (1, Some(Choice::Candidate(0))),
                (3, Some(Choice::Blank)),
                (6, Some(Choice::Candidate(1))),
                (7, Some(Choice::Invalid)),
                (1_000, Some(Choice::Candidate(2))),
                (4_321, Some(Choice::Candidate(1))),
                (77, Some(Choice::Candidate(0))),
                (12_345, None),
            ],
        ];
        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let fixture = fixture(policy.clone());
            for voters in &electorates {
                let batches = fixture.weight_batches(voters);
                let cast = cast_weight(voters);

                let batched = fixture.tally(batches.clone(), cast).await;
                let repeated = fixture.tally(expanded(&batches), cast).await;

                assert_eq!(batched, repeated, "{policy:?}");
                assert_eq!(
                    fixture.contest_result(&batched)["total_votes"],
                    serde_json::json!(cast),
                    "{policy:?}"
                );
            }
            let trace = fixture
                .contest_result(
                    &fixture
                        .tally(fixture.weight_batches(&electorates[0]), 108)
                        .await,
                )
                .clone();
            assert_eq!(
                candidate_total(&trace, &fixture.contest.candidates[0].id),
                6
            );
            assert_eq!(
                candidate_total(&trace, &fixture.contest.candidates[1].id),
                102
            );
        }
    }

    /// Far above the 1 000 000 the expansion was capped at, and with single
    /// voters at 150 000 and 1 000 000: what reaches velvet is one ballot per
    /// batch each weight sets, and the totals are exact.
    #[tokio::test]
    async fn a_summed_weight_of_twelve_million_tallies_exactly() {
        let voters = vec![
            (150_000, Some(Choice::Candidate(0))),
            (1_000_000, Some(Choice::Candidate(1))),
            (10_849_999, Some(Choice::Candidate(0))),
            (1, Some(Choice::Candidate(1))),
        ];
        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let fixture = fixture(policy.clone());
            let batches = fixture.weight_batches(&voters);
            let ballots: usize = batches.iter().map(|batch| batch.plaintexts.len()).sum();
            let set_bits: u32 = voters.iter().map(|(weight, _)| weight.count_ones()).sum();
            assert_eq!(ballots, set_bits as usize);

            let results = fixture.tally(batches, 12_000_000).await;
            let contest_result = fixture.contest_result(&results);

            assert_eq!(
                candidate_total(contest_result, &fixture.contest.candidates[0].id),
                10_999_999,
                "{policy:?}"
            );
            assert_eq!(
                candidate_total(contest_result, &fixture.contest.candidates[1].id),
                1_000_001,
                "{policy:?}"
            );
            assert_eq!(contest_result["total_votes"], 12_000_000, "{policy:?}");
            assert_eq!(
                contest_result["extended_metrics"]["total_weight"], 12_000_000,
                "{policy:?}"
            );
        }
    }

    /// A plaintext that does not decode, in a batch its voter's weight
    /// multiplies, is counted as that many invalid votes, like any other
    /// ballot in the batch.
    #[tokio::test]
    async fn an_undecodable_plaintext_counts_its_batch_multiplier_as_invalid() {
        let undecodable = [0xFF; 30];
        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let fixture = fixture(policy.clone());
            let mut batches = fixture.weight_batches(&[(5, Some(Choice::Candidate(0)))]);
            let times_four = batches
                .iter_mut()
                .find(|batch| batch.multiplier == 4)
                .unwrap();
            times_four.plaintexts.push(undecodable);

            let results = fixture.tally(batches, 9).await;
            let contest_result = fixture.contest_result(&results);

            assert_eq!(contest_result["total_votes"], 9, "{policy:?}");
            assert_eq!(contest_result["total_invalid_votes"], 4, "{policy:?}");
            assert_eq!(contest_result["invalid_votes"]["implicit"], 4, "{policy:?}");
            assert_eq!(contest_result["total_valid_votes"], 5, "{policy:?}");
            assert_eq!(
                candidate_total(contest_result, &fixture.contest.candidates[0].id),
                5,
                "{policy:?}"
            );
        }
    }

    /// Velvet run again into the output directories of an earlier run, with
    /// input that no longer has one of that run's batches, counts only the
    /// batches its input has: no decoded batch is left over to count again.
    #[tokio::test]
    async fn a_rerun_into_the_same_output_counts_only_the_current_batches() {
        let earlier = vec![(3, Some(Choice::Candidate(0)))];
        let current = vec![(1, Some(Choice::Candidate(0)))];
        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let fixture = fixture(policy.clone());
            let tally_folder = Arc::new(tempfile::tempdir().unwrap());

            fixture
                .tally_in(&tally_folder, fixture.weight_batches(&earlier), 3)
                .await;
            fs::remove_dir_all(tally_folder.path().join("input")).unwrap();
            let rerun = fixture
                .tally_in(&tally_folder, fixture.weight_batches(&current), 1)
                .await;

            assert_eq!(
                rerun,
                fixture.tally(fixture.weight_batches(&current), 1).await,
                "{policy:?}"
            );
        }
    }

    /// The generate-reports config windmill writes for a tally of
    /// `election_event`.
    async fn reports_pipe_config(election_event: &ElectionEvent) -> PipeConfigGenerateReports {
        let tally_session = TallySession {
            id: Uuid::new_v4().to_string(),
            tenant_id: election_event.tenant_id.clone(),
            election_event_id: election_event.id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: Some(serde_json::json!({ "executer_username": "admin" })),
            election_ids: None,
            area_ids: None,
            is_execution_completed: false,
            keys_ceremony_id: Uuid::new_v4().to_string(),
            execution_status: None,
            threshold: 1,
            configuration: None,
            tally_type: None,
            permission_label: None,
        };
        build_reports_pipe_config(
            &tally_session,
            election_event,
            "http://minio".to_string(),
            "public-assets".to_string(),
            None,
            String::new(),
            None,
            TallyType::ELECTORAL_RESULTS,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn the_reports_config_carries_the_event_number_format() {
        let mut election_event = fixture(ContestEncryptionPolicy::SINGLE_CONTEST).election_event;
        let config = reports_pipe_config(&election_event).await;
        assert_eq!(config.number_format_policy, None);

        election_event.presentation =
            Some(serde_json::json!({ "number_format_policy": "period-comma" }));
        let config = reports_pipe_config(&election_event).await;

        assert_eq!(
            config.number_format_policy,
            Some(NumberFormatPolicy::PeriodComma)
        );
    }

    /// A plaintext that does not decode still takes its place in the ballots
    /// file, so the file keeps one line per decrypted plaintext.
    #[test]
    fn decode_plaintexts_to_biguints_keeps_one_line_per_plaintext() {
        let valid = encode_vec_to_array(&vec![5]).expect("plaintext should encode");
        let oversized_length = [0xFF; 30];

        let lines =
            decode_plaintexts_to_biguints(&vec![valid, oversized_length], &Contest::default());

        assert_eq!(
            lines,
            vec!["5".to_string(), MALFORMED_PLAINTEXT_LINE.to_string()]
        );
    }
    /// The implementation `create_election_configs_blocking` replaced: each
    /// area-contest deep-cloned the election's config, pushed its ballot style
    /// and inserted it back, so every ballot style was listed once per
    /// area-contest. Kept as the reference for the expected output.
    fn election_configs_by_cloning(
        area_contests: &Vec<AreaContestDataType>,
        cast_votes_count: &Vec<ElectionCastVotes>,
        scheduled_events: &Vec<ScheduledEvent>,
        elections_single_map: &HashMap<String, Election>,
        areas: &Vec<TreeNodeArea>,
        default_lang: &str,
        election_event: &ElectionEvent,
    ) -> HashMap<String, ElectionConfig> {
        let mut elections_map: HashMap<String, ElectionConfig> = HashMap::new();
        let election_event_annotations: HashMap<String, String> = election_event
            .annotations
            .clone()
            .map(|annotations| deserialize_value(annotations).unwrap_or(Default::default()))
            .unwrap_or(Default::default());
        for area_contest in area_contests {
            let election_id = area_contest.contest.election_id.clone();
            let election_opt = elections_single_map.get(&election_id);
            let election_annotations: HashMap<String, String> = election_opt
                .map(|election| {
                    election
                        .annotations
                        .clone()
                        .map(|a| deserialize_value(a).unwrap_or(Default::default()))
                        .unwrap_or(Default::default())
                })
                .unwrap_or(Default::default());
            let cast = cast_votes_count
                .iter()
                .find(|data| data.election_id == election_id);
            let dates = election_opt
                .map(|election| get_election_dates(election, scheduled_events).unwrap());
            let mut velvet_election = match elections_map.get(&election_id) {
                Some(election) => election.clone(),
                None => ElectionConfig {
                    id: parse_uuid_v4(&election_id).unwrap(),
                    name: election_opt
                        .map(|e| e.get_name(&default_lang.to_string()))
                        .unwrap_or_default(),
                    alias: election_opt
                        .and_then(|e| e.get_alias(&default_lang.to_string()))
                        .unwrap_or_default(),
                    description: election_opt
                        .map(|e| e.description.clone().unwrap_or_default())
                        .unwrap_or_default(),
                    annotations: election_annotations,
                    election_event_annotations: election_event_annotations.clone(),
                    dates,
                    tenant_id: parse_uuid_v4(&area_contest.contest.tenant_id).unwrap(),
                    election_event_id: parse_uuid_v4(&area_contest.contest.election_event_id)
                        .unwrap(),
                    census: cast.map(|d| d.census as u64).unwrap_or(0),
                    total_votes: cast.map(|d| d.cast_votes as u64).unwrap_or(0),
                    ballot_styles: Default::default(),
                    areas: areas.clone(),
                    presentation: election_opt.map(|e| e.get_presentation().unwrap_or_default()),
                },
            };
            velvet_election
                .ballot_styles
                .push(area_contest.ballot_style.to_ballot_style());
            elections_map.insert(election_id, velvet_election);
        }
        elections_map
    }

    /// The one intended change: each ballot style once, at its first
    /// position.
    fn dedup_by_id(ballot_styles: &[BallotStyle]) -> Vec<BallotStyle> {
        let mut seen = HashSet::new();
        ballot_styles
            .iter()
            .filter(|ballot_style| seen.insert(ballot_style.id.clone()))
            .cloned()
            .collect()
    }

    fn synthetic_election(
        fixture: &Fixture,
        election_id: &Uuid,
        name: &str,
        annotations: Option<serde_json::Value>,
    ) -> Election {
        Election {
            id: election_id.to_string(),
            tenant_id: fixture.area.tenant_id.clone(),
            election_event_id: fixture.area.election_event_id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations,
            description: Some(format!("{name} description")),
            presentation: None,
            status: None,
            eml: None,
            external_id: None,
            num_allowed_revotes: None,
            is_consolidated_ballot_encoding: None,
            spoil_ballot_option: None,
            is_kiosk: None,
            voting_channels: None,
            image_document_id: None,
            statistics: None,
            receipts: None,
            permission_label: None,
            initialization_report_generated: None,
            keys_ceremony_id: None,
        }
    }

    /// `per_election` area-contests for each election, distinct ballot style
    /// ids, and the same ballot style repeated for the area-contests that
    /// share an area (several contests per area).
    fn synthetic_area_contests(
        fixture: &Fixture,
        election_ids: &[Uuid],
        per_election: usize,
        keep_contests: bool,
    ) -> Vec<AreaContestDataType> {
        let tenant_id = Uuid::parse_str(&fixture.area.tenant_id).unwrap();
        let event_id = Uuid::parse_str(&fixture.area.election_event_id).unwrap();
        let mut area_contests = vec![];
        // interleave the elections, as the real input does not group them
        for index in 0..per_election {
            for election_id in election_ids {
                let area_id = Uuid::new_v4();
                let mut ballot_style =
                    get_ballot_style_1(&tenant_id, &event_id, election_id, &area_id);
                if !keep_contests {
                    ballot_style.contests = vec![];
                }
                let mut ballot_style = Arc::new(TallyBallotStyle::from(ballot_style));
                let mut contest = fixture.contest.clone();
                contest.id = Uuid::new_v4().to_string();
                contest.election_id = election_id.to_string();
                contest.tenant_id = tenant_id.to_string();
                contest.election_event_id = event_id.to_string();
                let mut area = fixture.area.clone();
                area.id = area_id.to_string();
                let mut area = Arc::new(area);
                let count = area_contests.len();
                // every third area-contest is another contest of the previous
                // area, so it repeats that area's ballot style
                if index % 3 == 2 {
                    if let Some(previous) =
                        area_contests.get(count.saturating_sub(election_ids.len()))
                    {
                        let previous: &AreaContestDataType = previous;
                        ballot_style = Arc::clone(&previous.ballot_style);
                        area = Arc::clone(&previous.area);
                    }
                }
                area_contests.push(AreaContestDataType {
                    plaintext_batches: vec![],
                    contest: Arc::new(contest),
                    ballot_style,
                    eligible_voters: 1,
                    area,
                    auditable_votes: 0,
                    votes_by_channel: None,
                });
            }
        }
        area_contests
    }

    fn write_election_configs(
        base: &Path,
        election_ids: &[Uuid],
        area_contests: &Vec<AreaContestDataType>,
        cast_votes_count: &Vec<ElectionCastVotes>,
        elections: HashMap<String, Election>,
        areas: Vec<TreeNodeArea>,
        election_event: &ElectionEvent,
    ) -> HashMap<String, serde_json::Value> {
        for election_id in election_ids {
            fs::create_dir_all(base.join(format!("input/default/configs/election__{election_id}")))
                .unwrap();
        }
        create_election_configs_blocking(
            base,
            collect_election_ballot_styles(area_contests),
            cast_votes_count,
            &vec![],
            &elections,
            &areas,
            "en",
            election_event,
        )
        .unwrap();
        election_ids
            .iter()
            .map(|election_id| {
                (
                    election_id.to_string(),
                    serde_json::from_str(
                        &fs::read_to_string(election_config_path(base, election_id)).unwrap(),
                    )
                    .unwrap(),
                )
            })
            .collect()
    }

    fn election_config_path(base: &Path, election_id: &Uuid) -> PathBuf {
        base.join(format!(
            "input/default/configs/election__{election_id}/election-config.json"
        ))
    }

    /// Everything but the ballot styles is what the cloning implementation
    /// wrote; the ballot styles are its list with each style kept once, at
    /// its first position. That list used to have one entry per area-contest.
    #[test]
    fn election_configs_match_the_cloning_implementation() {
        let fixture = fixture(ContestEncryptionPolicy::SINGLE_CONTEST);
        let election_ids: Vec<Uuid> = (0..4).map(|_| Uuid::new_v4()).collect();
        // the last election is not in the elections map: empty name and dates
        let elections: HashMap<String, Election> = election_ids[..3]
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let annotations = (index == 1).then(|| serde_json::json!({"key": "value"}));
                (
                    id.to_string(),
                    synthetic_election(&fixture, id, &format!("Election {index}"), annotations),
                )
            })
            .collect();
        let cast_votes_count = vec![
            ElectionCastVotes {
                election_id: election_ids[0].to_string(),
                census: 120,
                cast_votes: 45,
            },
            ElectionCastVotes {
                election_id: election_ids[2].to_string(),
                census: 7,
                cast_votes: 3,
            },
        ];
        let area_contests = synthetic_area_contests(&fixture, &election_ids, 30, true);
        let areas: Vec<TreeNodeArea> = (0..5)
            .map(|index| {
                let mut area = fixture.area.clone();
                area.id = Uuid::new_v4().to_string();
                area.name = Some(format!("Area {index}"));
                (&area).into()
            })
            .collect();

        let mut expected_configs = election_configs_by_cloning(
            &area_contests,
            &cast_votes_count,
            &vec![],
            &elections,
            &areas,
            "en",
            &fixture.election_event,
        );
        assert_eq!(
            expected_configs[&election_ids[0].to_string()]
                .ballot_styles
                .len(),
            30,
            "the cloning implementation lists a style per area-contest"
        );
        for config in expected_configs.values_mut() {
            let mut styles = dedup_by_id(&config.ballot_styles.to_ballot_styles());
            styles.sort_by(|left, right| left.area_id.cmp(&right.area_id));
            config.ballot_styles = styles.into();
        }
        let expected: HashMap<String, serde_json::Value> = expected_configs
            .iter()
            .map(|(id, config)| (id.clone(), serde_json::to_value(config).unwrap()))
            .collect();
        assert_eq!(expected.len(), 4);

        let dir = tempfile::tempdir().unwrap();
        let actual = write_election_configs(
            dir.path(),
            &election_ids,
            &area_contests,
            &cast_votes_count,
            elections,
            areas,
            &fixture.election_event,
        );

        assert_eq!(actual, expected);
        // one style per area: every third area-contest is a second contest of
        // the area before it, so 30 area-contests have 20 styles, by area id
        let styles = actual[&election_ids[0].to_string()]["ballot_styles"]["styles"]
            .as_array()
            .unwrap();
        assert_eq!(styles.len(), 20);
        let area_ids: Vec<&str> = styles
            .iter()
            .map(|style| style["area_id"].as_str().unwrap())
            .collect();
        let mut sorted = area_ids.clone();
        sorted.sort();
        assert_eq!(area_ids, sorted);
    }

    /// What `create_election_configs_blocking` wrote for one election before
    /// it serialized borrowed ballot styles and areas: an owned
    /// `ElectionConfig` holding a deep copy of each.
    fn election_config_bytes_by_copying(
        election_styles: &ElectionBallotStyles,
        cast_votes_count: &[ElectionCastVotes],
        scheduled_events: &Vec<ScheduledEvent>,
        elections_single_map: &HashMap<String, Election>,
        areas: &[TreeNodeArea],
        default_lang: &str,
        election_event: &ElectionEvent,
    ) -> Vec<u8> {
        let default_lang = default_lang.to_string();
        let election_event_annotations: HashMap<String, String> = election_event
            .annotations
            .clone()
            .map(|annotations| deserialize_value(annotations).unwrap_or(Default::default()))
            .unwrap_or(Default::default());
        let election_id = &election_styles.election_id;
        let election_opt = elections_single_map.get(election_id);
        let election_cast_votes_count = cast_votes_count
            .iter()
            .find(|data| &data.election_id == election_id);
        let election = ElectionConfig {
            id: parse_uuid_v4(election_id).unwrap(),
            name: election_opt
                .map(|election| election.get_name(&default_lang))
                .unwrap_or("".to_string()),
            alias: election_opt
                .and_then(|e| e.get_alias(&default_lang))
                .unwrap_or("".to_string()),
            description: election_opt
                .map(|election| election.description.clone().unwrap_or("".to_string()))
                .unwrap_or("".to_string()),
            annotations: election_opt
                .map(|election| {
                    election
                        .annotations
                        .clone()
                        .map(|annotations| {
                            deserialize_value(annotations).unwrap_or(Default::default())
                        })
                        .unwrap_or(Default::default())
                })
                .unwrap_or(Default::default()),
            election_event_annotations: election_event_annotations.clone(),
            dates: election_opt
                .map(|election| get_election_dates(&election, &scheduled_events).unwrap()),
            tenant_id: parse_uuid_v4(&election_styles.tenant_id).unwrap(),
            election_event_id: parse_uuid_v4(&election_styles.election_event_id).unwrap(),
            census: election_cast_votes_count
                .map(|data| data.census as u64)
                .unwrap_or(0),
            total_votes: election_cast_votes_count
                .map(|data| data.cast_votes as u64)
                .unwrap_or(0),
            ballot_styles: {
                let mut styles: Vec<BallotStyle> = election_styles
                    .ballot_styles
                    .iter()
                    .map(|ballot_style| ballot_style.to_ballot_style())
                    .collect();
                styles.sort_by(|left, right| left.area_id.cmp(&right.area_id));
                styles.into()
            },
            areas: areas.to_vec(),
            presentation: election_opt
                .map(|election| election.get_presentation().unwrap_or_default()),
        };
        let mut bytes = serde_json::to_vec(&election).unwrap();
        bytes.push(b'\n');
        bytes
    }

    /// The election configs are written from borrowed ballot styles and
    /// areas with the content the owned copies had. Only the order of the keys
    /// of hash maps differs: the owned copies write them in hash order.
    #[test]
    fn election_configs_are_written_as_from_owned_copies() {
        let mut fixture = fixture(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
        fixture.election_event.annotations = Some(serde_json::json!({"event-key": "value"}));
        let election_ids: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
        // the last election is not in the elections map
        let elections: HashMap<String, Election> = election_ids[..2]
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let annotations = (index == 1).then(|| serde_json::json!({"key": "value"}));
                (
                    id.to_string(),
                    synthetic_election(&fixture, id, &format!("Election {index}"), annotations),
                )
            })
            .collect();
        let cast_votes_count = vec![ElectionCastVotes {
            election_id: election_ids[1].to_string(),
            census: 120,
            cast_votes: 45,
        }];
        let area_contests = synthetic_area_contests(&fixture, &election_ids, 12, true);
        let areas: Vec<TreeNodeArea> = (0..5)
            .map(|index| {
                let mut area = fixture.area.clone();
                area.id = Uuid::new_v4().to_string();
                area.parent_id = (index > 0).then(|| fixture.area.id.clone());
                (&area).into()
            })
            .collect();
        let election_ballot_styles = collect_election_ballot_styles(&area_contests);
        let dir = tempfile::tempdir().unwrap();
        for election_id in &election_ids {
            fs::create_dir_all(
                dir.path()
                    .join(format!("input/default/configs/election__{election_id}")),
            )
            .unwrap();
        }

        create_election_configs_blocking(
            dir.path(),
            election_ballot_styles.clone(),
            &cast_votes_count,
            &vec![],
            &elections,
            &areas,
            "en",
            &fixture.election_event,
        )
        .unwrap();

        assert_eq!(election_ballot_styles.len(), 3);
        for election_styles in &election_ballot_styles {
            assert!(!election_styles.ballot_styles.is_empty());
            let expected = election_config_bytes_by_copying(
                election_styles,
                &cast_votes_count,
                &vec![],
                &elections,
                &areas,
                "en",
                &fixture.election_event,
            );
            let actual = fs::read(election_config_path(
                dir.path(),
                &Uuid::parse_str(&election_styles.election_id).unwrap(),
            ))
            .unwrap();
            assert_eq!(actual.last(), Some(&b'\n'));
            let mut actual: serde_json::Value = serde_json::from_slice(&actual).unwrap();
            let mut expected: serde_json::Value = serde_json::from_slice(&expected).unwrap();
            actual.sort_all_objects();
            expected.sort_all_objects();
            assert_eq!(
                serde_json::to_string(&actual).unwrap(),
                serde_json::to_string(&expected).unwrap()
            );
        }
    }

    /// The same input, with its area-contests in another order and its hash
    /// maps built anew, writes the same `election-config.json` byte for byte.
    /// The database returns the area-contests in an order that changes
    /// between runs, and a hash map iterates in an order of its own.
    #[test]
    fn election_configs_are_byte_identical_for_the_same_input_in_any_order() {
        let mut fixture = fixture(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
        let keys: Vec<String> = (0..12).map(|index| format!("key-{index}")).collect();
        let annotations = serde_json::Value::Object(
            keys.iter()
                .map(|key| (key.clone(), serde_json::json!(format!("value {key}"))))
                .collect(),
        );
        fixture.election_event.annotations = Some(annotations.clone());
        let election_ids: Vec<Uuid> = (0..2).map(|_| Uuid::new_v4()).collect();
        let elections: HashMap<String, Election> = election_ids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                (
                    id.to_string(),
                    synthetic_election(
                        &fixture,
                        id,
                        &format!("Election {index}"),
                        Some(annotations.clone()),
                    ),
                )
            })
            .collect();
        let cast_votes_count = vec![ElectionCastVotes {
            election_id: election_ids[0].to_string(),
            census: 120,
            cast_votes: 45,
        }];
        let area_contests = synthetic_area_contests(&fixture, &election_ids, 30, true);
        let areas: Vec<TreeNodeArea> = area_contests
            .iter()
            .map(|area_contest| (&*area_contest.area).into())
            .collect();

        // Each distinct style rebuilt with translations in a fresh map, still
        // shared by the area-contests that shared it.
        let with_translations = |area_contests: &[AreaContestDataType], reverse: bool| {
            let mut keys = keys.clone();
            if reverse {
                keys.reverse();
            }
            let mut rebuilt: HashMap<String, Arc<TallyBallotStyle>> = HashMap::new();
            area_contests
                .iter()
                .map(|area_contest| {
                    let style = rebuilt
                        .entry(area_contest.ballot_style.id.clone())
                        .or_insert_with(|| {
                            let mut style = area_contest.ballot_style.to_ballot_style();
                            for contest in &mut style.contests {
                                contest.name_i18n = Some(
                                    keys.iter()
                                        .map(|key| (key.clone(), Some(format!("name {key}"))))
                                        .collect(),
                                );
                            }
                            Arc::new(TallyBallotStyle::from(style))
                        });
                    AreaContestDataType {
                        ballot_style: Arc::clone(style),
                        ..area_contest.clone()
                    }
                })
                .collect::<Vec<_>>()
        };
        let in_order = with_translations(&area_contests, false);
        // reversed, then every other one moved to the back
        let mut reversed = area_contests.clone();
        reversed.reverse();
        let (even, odd): (Vec<_>, Vec<_>) = reversed
            .into_iter()
            .enumerate()
            .partition(|(index, _)| index % 2 == 0);
        let shuffled: Vec<AreaContestDataType> = even
            .into_iter()
            .chain(odd)
            .map(|(_, area_contest)| area_contest)
            .collect();
        let shuffled = with_translations(&shuffled, true);

        let write = |area_contests: &Vec<AreaContestDataType>| -> Vec<Vec<u8>> {
            let dir = tempfile::tempdir().unwrap();
            write_election_configs(
                dir.path(),
                &election_ids,
                area_contests,
                &cast_votes_count,
                elections.clone(),
                areas.clone(),
                &fixture.election_event,
            );
            election_ids
                .iter()
                .map(|election_id| fs::read(election_config_path(dir.path(), election_id)).unwrap())
                .collect()
        };
        let first = write(&in_order);
        let second = write(&shuffled);

        for (first, second) in first.iter().zip(&second) {
            assert_eq!(
                String::from_utf8_lossy(first),
                String::from_utf8_lossy(second)
            );
        }
    }

    /// The config used to be deep-cloned for every area-contest, so a large
    /// election took time quadratic in its area-contests.
    #[test]
    fn election_configs_scale_linearly_in_the_area_contests() {
        let fixture = fixture(ContestEncryptionPolicy::SINGLE_CONTEST);
        let election_ids = vec![Uuid::new_v4()];
        let area_contests = synthetic_area_contests(&fixture, &election_ids, 20_000, false);
        let distinct_styles = area_contests
            .iter()
            .map(|area_contest| area_contest.ballot_style.id.clone())
            .collect::<HashSet<_>>()
            .len();
        let areas: Vec<TreeNodeArea> = (0..100)
            .map(|index| {
                let mut area = fixture.area.clone();
                area.id = Uuid::new_v4().to_string();
                area.name = Some(format!("Area {index}"));
                (&area).into()
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();

        let start = std::time::Instant::now();
        let actual = write_election_configs(
            dir.path(),
            &election_ids,
            &area_contests,
            &vec![],
            HashMap::new(),
            areas,
            &fixture.election_event,
        );
        let elapsed = start.elapsed();
        eprintln!("20,000 area-contests in one election: {elapsed:?}");

        // one style per area, not per area-contest
        assert_eq!(distinct_styles, 13_334);
        assert_eq!(
            actual[&election_ids[0].to_string()]["ballot_styles"]["styles"]
                .as_array()
                .unwrap()
                .len(),
            distinct_styles
        );
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }

    fn style_for_area(
        fixture: &Fixture,
        area_id: &str,
        weight: u64,
        tally_operation: &str,
    ) -> BallotStyle {
        let mut ballot_style = fixture.ballot_style.clone();
        ballot_style.id = Uuid::new_v4().to_string();
        ballot_style.area_id = area_id.to_string();
        ballot_style.area_annotations = Some(
            serde_json::from_value(
                serde_json::json!({"weight": weight, "tally_operation": tally_operation}),
            )
            .unwrap(),
        );
        ballot_style
    }

    /// Velvet reads the ballot styles only by area id, first match winning:
    /// the area weight and tally operation in do_tally, and the encoding mode
    /// in the multi-contest decode. Each must find the same style in the
    /// deduplicated list as in the one with a copy per area-contest, even for
    /// an area with two different styles.
    #[test]
    fn deduplicated_ballot_styles_keep_every_velvet_lookup() {
        use sequent_core::types::ceremonies::CountingAlgType;
        use velvet::pipes::do_tally::counting_algorithm::utils::AreaBallotStyles;
        let fixture = fixture(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
        let area_ids: Vec<String> = (0..6).map(|_| Uuid::new_v4().to_string()).collect();
        let styles: Vec<Arc<TallyBallotStyle>> = vec![
            style_for_area(&fixture, &area_ids[0], 2, "aggregate-results"),
            style_for_area(&fixture, &area_ids[1], 3, "process-ballots-all"),
            // a second, different style for area 0, after its first one
            style_for_area(&fixture, &area_ids[0], 7, "process-ballots-all"),
            style_for_area(&fixture, &area_ids[2], 5, "aggregate-results"),
        ]
        .into_iter()
        .map(|style| Arc::new(TallyBallotStyle::from(style)))
        .collect();
        // several contests per area, the styles interleaved and repeated
        let order = [0, 0, 1, 2, 0, 1, 3, 2, 3, 3, 0];
        let area_contests: Vec<AreaContestDataType> = order
            .iter()
            .map(|index| {
                let ballot_style = Arc::clone(&styles[*index]);
                let mut area = fixture.area.clone();
                area.id = ballot_style.area_id.clone();
                let mut contest = fixture.contest.clone();
                contest.id = Uuid::new_v4().to_string();
                AreaContestDataType {
                    plaintext_batches: vec![],
                    contest: Arc::new(contest),
                    ballot_style,
                    eligible_voters: 0,
                    area: Arc::new(area),
                    auditable_votes: 0,
                    votes_by_channel: None,
                }
            })
            .collect();

        let duplicated: Vec<BallotStyle> = area_contests
            .iter()
            .map(|area_contest| area_contest.ballot_style.to_ballot_style())
            .collect();
        let collected = collect_election_ballot_styles(&area_contests);
        assert_eq!(collected.len(), 1);
        let deduplicated: Vec<BallotStyle> = collected[0]
            .ballot_styles
            .iter()
            .map(|ballot_style| ballot_style.to_ballot_style())
            .collect();
        assert_eq!(deduplicated.len(), 4);
        assert_eq!(deduplicated, dedup_by_id(&duplicated));

        // the order the election config lists them in
        let config_ordered: Vec<BallotStyle> =
            config_ordered_ballot_styles(&collected[0].ballot_styles)
                .into_iter()
                .map(|ballot_style| ballot_style.to_ballot_style())
                .collect();

        let deduplicated_shared = SharedBallotStyles::from(deduplicated.clone());
        let duplicated_shared = SharedBallotStyles::from(duplicated.clone());
        let config_shared = shared_ballot_styles(&collected[0].ballot_styles);
        assert_eq!(config_shared.to_ballot_styles(), config_ordered);
        let deduplicated_by_area = AreaBallotStyles::new(&deduplicated_shared);
        let duplicated_by_area = AreaBallotStyles::new(&duplicated_shared);
        let config_by_area = AreaBallotStyles::new(&config_shared);
        // areas with one style, two styles, and none at all
        for area_id in &area_ids {
            let area_uuid = Uuid::parse_str(area_id).unwrap();
            for by_area in [&deduplicated_by_area, &config_by_area] {
                assert_eq!(
                    by_area.weight(&area_uuid),
                    duplicated_by_area.weight(&area_uuid),
                );
                for counting_alg in [
                    CountingAlgType::PluralityAtLarge,
                    CountingAlgType::InstantRunoff,
                ] {
                    assert_eq!(
                        by_area.tally_operation(counting_alg.clone(), &area_uuid),
                        duplicated_by_area.tally_operation(counting_alg, &area_uuid),
                    );
                }
            }
            let first = |styles: &[BallotStyle]| {
                styles
                    .iter()
                    .find(|ballot_style| &ballot_style.area_id == area_id)
                    .map(|ballot_style| ballot_style.clone())
            };
            assert_eq!(first(&deduplicated), first(&duplicated));
            assert_eq!(first(&config_ordered), first(&duplicated));
        }
        assert_eq!(
            *deduplicated_by_area.weight(&Uuid::parse_str(&area_ids[0]).unwrap()),
            Some(2)
        );
    }

    /// The size of `election-config.json` for an election with 5,000 areas of
    /// three contests each, before (a ballot style per area-contest) and after
    /// (the shared form: election fields and contests once, a few fields per
    /// area).
    #[test]
    fn election_config_size_for_5000_areas_of_3_contests() {
        let fixture = fixture(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
        let tenant_id = Uuid::parse_str(&fixture.area.tenant_id).unwrap();
        let event_id = Uuid::parse_str(&fixture.area.election_event_id).unwrap();
        let election_id = Uuid::new_v4();
        let mut area_contests = vec![];
        let mut areas: Vec<TreeNodeArea> = vec![];
        for _ in 0..5_000 {
            let area_id = Uuid::new_v4();
            let mut area = fixture.area.clone();
            area.id = area_id.to_string();
            areas.push((&area).into());
            let area = Arc::new(area);
            let mut ballot_style =
                get_ballot_style_1(&tenant_id, &event_id, &election_id, &area_id);
            ballot_style.contests = (0..3)
                .map(|index| {
                    let mut contest = fixture.contest.clone();
                    contest.id = format!("00000000-0000-4000-8000-00000000000{index}");
                    contest.election_id = election_id.to_string();
                    contest
                })
                .collect();
            let ballot_style = Arc::new(TallyBallotStyle::from(ballot_style));
            for contest in &ballot_style.contests {
                area_contests.push(AreaContestDataType {
                    plaintext_batches: vec![],
                    contest: Arc::clone(contest),
                    ballot_style: Arc::clone(&ballot_style),
                    eligible_voters: 0,
                    area: Arc::clone(&area),
                    auditable_votes: 0,
                    votes_by_channel: None,
                });
            }
        }

        let dir = tempfile::tempdir().unwrap();
        write_election_configs(
            dir.path(),
            &[election_id],
            &area_contests,
            &vec![],
            HashMap::new(),
            areas,
            &fixture.election_event,
        );
        let path = election_config_path(dir.path(), &election_id);
        let after = fs::metadata(&path).unwrap().len() as usize;

        // The file as it was: the same config with a copy of the ballot style
        // for every area-contest. The cloning implementation itself copies the
        // whole config once per area-contest, far too slow to run at this
        // size, so the copies are put back here instead. Compact JSON has the
        // same length whatever the order of an object's keys.
        let mut config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            config["ballot_styles"]["styles"].as_array().unwrap().len(),
            5_000
        );
        // velvet reads back exactly the ballot styles, each once
        let read: ElectionConfig =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let mut seen = HashSet::new();
        let mut expected_styles: Vec<BallotStyle> = area_contests
            .iter()
            .filter(|area_contest| seen.insert(area_contest.ballot_style.id.clone()))
            .map(|area_contest| area_contest.ballot_style.to_ballot_style())
            .collect();
        expected_styles.sort_by(|left, right| left.area_id.cmp(&right.area_id));
        assert_eq!(read.ballot_styles.to_ballot_styles(), expected_styles);
        assert_eq!(read.ballot_styles.contest_count(), 3);
        assert_eq!(read.ballot_styles.shared_count(), 1);
        config["ballot_styles"] = serde_json::Value::Array(
            area_contests
                .iter()
                .map(|area_contest| {
                    serde_json::to_value(area_contest.ballot_style.to_ballot_style()).unwrap()
                })
                .collect(),
        );
        let before = serde_json::to_string(&config).unwrap().len() + 1;

        eprintln!(
            "election-config.json for 5,000 areas x 3 contests: {before} bytes before, \
             {after} bytes after"
        );
        assert!(after * 2 < before, "{after} is not well below {before}");
        // the area tree, the same size before and after, aside, every area
        // costs a few hundred bytes rather than a ballot style
        let areas_bytes = serde_json::to_string(&config["areas"]).unwrap().len();
        assert!(
            after - areas_bytes < 5_000 * 400,
            "{} bytes besides the areas",
            after - areas_bytes
        );
    }

    /// The contest configs used to be rewritten for every area-contest of the
    /// contest, the last write winning. Writing each once, from the last
    /// area-contest, must leave exactly the same input tree.
    #[test]
    fn contest_configs_written_once_match_the_rewrite_per_area_contest() {
        let fixture = fixture(ContestEncryptionPolicy::SINGLE_CONTEST);
        let election_ids: Vec<Uuid> = (0..2).map(|_| Uuid::new_v4()).collect();
        let mut area_contests = synthetic_area_contests(&fixture, &election_ids, 12, true);
        // the same contest in several areas, its copies differing so that the
        // test can tell which one is left on disk
        let shared = area_contests[0].contest.clone();
        for (index, position) in [0usize, 4, 10, 16].into_iter().enumerate() {
            let mut contest = Contest::clone(&shared);
            contest.name = Some(format!("copy {index}"));
            area_contests[position].contest = Arc::new(contest);
        }
        let tie_resolutions = HashMap::from([(
            shared.id.clone(),
            vec![TallySessionResolutionData {
                round_number: Some(1),
                tied_candidate_ids: vec!["a".to_string(), "b".to_string()],
                vote_count: 3,
                method_used: sequent_core::types::ceremonies::TieBreakingMethod::Random,
                resolved_by_candidate_id: Some("a".to_string()),
            }],
        )]);
        let tally_session = TallySession {
            id: Uuid::new_v4().to_string(),
            tenant_id: fixture.area.tenant_id.clone(),
            election_event_id: fixture.area.election_event_id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            election_ids: None,
            area_ids: None,
            is_execution_completed: false,
            keys_ceremony_id: Uuid::new_v4().to_string(),
            execution_status: None,
            threshold: 1,
            configuration: None,
            tally_type: None,
            permission_label: None,
        };

        let once = tempfile::tempdir().unwrap();
        prepare_tally_inputs(
            once.path(),
            &area_contests,
            &vec![],
            &tally_session,
            &tie_resolutions,
        )
        .unwrap();

        // the removed per-area-contest write, replayed in input order
        let rewritten = tempfile::tempdir().unwrap();
        prepare_tally_inputs(
            rewritten.path(),
            &area_contests,
            &vec![],
            &tally_session,
            &tie_resolutions,
        )
        .unwrap();
        for area_contest in &area_contests {
            let path = rewritten.path().join(format!(
                "input/{DEFAULT_DIR_CONFIGS}/election__{}/contest__{}/contest-config.json",
                area_contest.contest.election_id, area_contest.contest.id
            ));
            let mut contest = Contest::clone(&area_contest.contest);
            Contest::insert_tie_resolutions(
                &mut contest,
                tie_resolutions
                    .get(&area_contest.contest.id)
                    .unwrap_or(&vec![]),
            )
            .unwrap();
            let mut file = fs::File::create(path).unwrap();
            writeln!(file, "{}", serde_json::to_string(&contest).unwrap()).unwrap();
        }

        let tree = |base: &Path| -> BTreeMap<String, Vec<u8>> {
            WalkDir::new(base)
                .into_iter()
                .map(|entry| entry.unwrap())
                .filter(|entry| entry.file_type().is_file())
                .map(|entry| {
                    (
                        entry
                            .path()
                            .strip_prefix(base)
                            .unwrap()
                            .display()
                            .to_string(),
                        fs::read(entry.path()).unwrap(),
                    )
                })
                .collect()
        };
        let once_tree = tree(once.path());
        assert_eq!(once_tree, tree(rewritten.path()));
        let shared_config: serde_json::Value = serde_json::from_slice(
            &once_tree[&format!(
                "input/{DEFAULT_DIR_CONFIGS}/election__{}/contest__{}/contest-config.json",
                shared.election_id, shared.id
            )],
        )
        .unwrap();
        assert_eq!(shared_config["name"], "copy 3");
        assert!(shared_config["annotations"]["tie_resolutions"].is_string());
    }
}
