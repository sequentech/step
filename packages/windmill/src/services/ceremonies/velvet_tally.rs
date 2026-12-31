// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::area::get_areas_by_ids;
use crate::postgres::area_contest::{export_area_contests, get_area_contests_by_area_contest_ids};
use crate::postgres::candidate::export_candidate_csv;
use crate::postgres::contest::{export_contests, get_contest_by_election_ids};
use crate::postgres::election::{
    export_elections, get_display_voting_closes, get_elections, get_elections_by_ids,
    DisplayVotingClose,
};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::{get_report_copies, ReportType};
use crate::postgres::scheduled_event::find_scheduled_event_by_election_event_id;
use crate::services::cast_votes::ElectionCastVotes;
use crate::services::ceremonies::tally_ballot_styles::TallyBallotStyle;
use crate::services::consolidation::acm_json::get_acm_key_pair;
use crate::services::cpu_bound::{run_in_place_cpu_bound, spawn_cpu_bound};
use crate::services::database::get_hasura_pool;
use crate::services::election_dates::{apply_display_voting_close, get_election_dates};
use crate::services::rayon_pools::tally_pipe_pool;
use crate::services::reports::ballot_images::BallotImagesTemplate;
use crate::services::reports::electoral_results::insert_report_title;
use crate::services::reports::report_variables::{
    configuration_annotations, configuration_stamp, get_report_hash, platform_annotations,
};
use crate::services::reports::template_renderer::{
    ReportOriginatedFrom, ReportOrigins, TemplateRenderer,
};
use crate::services::reports::template_time::load_i18n_defaults;
use crate::services::tally_sheets::tally::create_tally_sheets_map;
use crate::services::temp_path::*;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use rusqlite::Connection;
use sequent_core::ballot::{
    Contest, ContestEncryptionPolicy, DecodedBallotsInclusionPolicy, ElectionPresentation,
    StringifiedPeriodDates,
};
use sequent_core::ballot_codec::PlaintextCodec;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::area_tree::TreeNodeArea;
use sequent_core::services::reports::template_time_variables;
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
use sequent_core::time_zones::effective_time_zone;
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
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
use velvet::pipes::pipe_inputs::AreaConfig;
use velvet::pipes::pipe_inputs::{
    DEFAULT_DIR_BALLOTS, DEFAULT_DIR_CONFIGS, DEFAULT_DIR_DATABASE, DEFAULT_DIR_TALLY_SHEETS,
};
use velvet::pipes::pipe_name::PipeName;
use velvet::pipes::shared_ballot_styles::{SharedBallotStyles, SortedKeys};

#[derive(Debug, Clone)]
pub struct AreaContestDataType {
    pub plaintexts: Vec<[u8; 30]>,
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
fn decode_plaintexts_to_biguints(plaintexts: &[[u8; 30]], contest: &Contest) -> Vec<String> {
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

/// Writes one area-contest's ballots file, area config and tally sheets.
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

    let biguit_ballots =
        decode_plaintexts_to_biguints(&area_contest.plaintexts, &area_contest.contest);

    let velvet_input_dir = base_tempdir.join("input");

    //// create ballots
    let ballots_path = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_BALLOTS}/election__{election_id}/contest__{contest_id}/area__{area_id}"
    ));
    fs::create_dir_all(&ballots_path)?;

    if ContestEncryptionPolicy::SINGLE_CONTEST == *contest_encryption_policy {
        let csv_ballots_path = ballots_path.join("ballots.csv");
        let mut csv_ballots_file = File::create(&csv_ballots_path)?;
        let buffer = biguit_ballots.join("\n").into_bytes();

        csv_ballots_file.write_all(&buffer)?;
    } else if ContestEncryptionPolicy::MULTIPLE_CONTESTS == *contest_encryption_policy {
        // For multiple contests, we store ballots in a more aggregated location
        let election_ballots_path = velvet_input_dir.join(format!(
            "{DEFAULT_DIR_BALLOTS}/election__{election_id}/area__{area_id}"
        ));

        fs::create_dir_all(&election_ballots_path)?;
        let csv_ballots_path = election_ballots_path.join("ballots.csv");
        let buffer = biguit_ballots.join("\n").into_bytes();

        // Use OpenOptions to append if file exists, create if not
        // FIXME: This fails here https://github.com/sequentech/step/blob/199d13b20d29bf1ea2bffbbc34fadd6fb35dbf1b/packages/sequent-core/src/ballot_codec/multi_ballot.rs#L687
        let mut csv_ballots_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&csv_ballots_path)?;

        csv_ballots_file.write_all(&buffer)?;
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
/// A contest has an area-contest per area it runs in, and its config is
/// written once, from the last of them. The areas' copies of a contest can
/// differ, when their ballot styles were published at different times, and
/// the last one is the one velvet counts with.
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
/// Velvet looks a ballot style up by area id and takes the first match. The
/// first copy of each style keeps its position relative to every other style,
/// so a lookup finds the style it would find with one copy per area-contest.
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
/// the same bytes. A test reads the file back as an `ElectionConfig`, so a
/// field added there and not here fails it.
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
    authoritative_closes: &HashMap<String, DisplayVotingClose>,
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
            let mut dates = get_election_dates(&election, scheduled_events.clone())
                .map_err(|e| anyhow::anyhow!("Error getting election dates {e}"))?;
            apply_display_voting_close(&mut dates, authoritative_closes.get(&election.id));
            Some(dates)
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
    let election_ids: Vec<String> = elections
        .iter()
        .map(|election| election.id.clone())
        .collect();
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

    let authoritative_closes = get_display_voting_closes(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        &election_ids,
    )
    .await?;

    let event = election_event.clone();

    run_in_tally_folder(tally_folder, move |base_tempdir| {
        create_election_configs_blocking(
            base_tempdir,
            election_ballot_styles,
            &cast_votes_count,
            &scheduled_events,
            &elections_single_map,
            &authoritative_closes,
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

/// The report a tally of `tally_type` draws.
fn tally_report_type(tally_type: &TallyType) -> ReportType {
    match tally_type {
        TallyType::ELECTORAL_RESULTS => ReportType::ELECTORAL_RESULTS,
        TallyType::INITIALIZATION_REPORT => ReportType::INITIALIZATION_REPORT,
    }
}

/// The stamp as Velvet's execution annotations carry it.
/// The platform's version and hash, as every report names them (meta#15598).
fn platform_execution_annotations() -> HashMap<String, String> {
    platform_annotations()
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

/// What the ballot images' reports say about their generation: the platform
/// and, where the event has one, its configuration.
fn ballot_images_annotations(stamp: Option<&ConfigurationStamp>) -> HashMap<String, String> {
    let mut annotations = platform_execution_annotations();
    if let Some(stamp) = stamp {
        annotations.extend(stamp_annotations(stamp));
    }
    annotations
}

fn stamp_annotations(stamp: &ConfigurationStamp) -> HashMap<String, String> {
    configuration_annotations(stamp)
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

#[derive(Debug, Serialize, Clone)]
struct VelvetTemplateData {
    pub title: String,
    pub file_logo: String,
    pub file_qrcode_lib: String,
    /// The public bucket's root, ending in `/`. A candidate photo's
    /// `presentation.urls[].url` (`tenant-<t>/document-<d>/<file>`) is relative
    /// to it, so a ballot images template draws it as
    /// `{{extra_data.public_bucket_url}}{{url}}` (meta#15621).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_bucket_url: Option<String>,
}

/// The root candidate photo urls are relative to: the bucket url the
/// renderer already loads the public assets from, with one trailing `/`.
fn public_bucket_url(minio_endpoint_base: &str) -> String {
    format!("{}/", minio_endpoint_base.trim_end_matches('/'))
}

#[instrument(skip_all, err)]
pub async fn build_ballot_images_pipe_config(
    tally_session: &TallySession,
    hasura_transaction: &Transaction<'_>,
    minio_endpoint_base: String,
    public_asset_path: String,
) -> Result<PipeConfigBallotImages> {
    build_images_pipe_config(
        tally_session,
        hasura_transaction,
        minio_endpoint_base,
        public_asset_path,
        false,
    )
    .await
}

/// The ballot images' pipe config with the VVPAT template: the second type
/// of ballot images (meta#15669).
#[instrument(skip_all, err)]
pub async fn build_vvpat_pipe_config(
    tally_session: &TallySession,
    hasura_transaction: &Transaction<'_>,
    minio_endpoint_base: String,
    public_asset_path: String,
) -> Result<PipeConfigBallotImages> {
    build_images_pipe_config(
        tally_session,
        hasura_transaction,
        minio_endpoint_base,
        public_asset_path,
        true,
    )
    .await
}

async fn build_images_pipe_config(
    tally_session: &TallySession,
    hasura_transaction: &Transaction<'_>,
    minio_endpoint_base: String,
    public_asset_path: String,
    vvpat: bool,
) -> Result<PipeConfigBallotImages> {
    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;

    let origins = ReportOrigins {
        tenant_id: tenant_id.to_string(),
        election_event_id: election_event_id.to_string(),
        election_id: None,
        template_alias: None,
        voter_id: None,
        report_origin: ReportOriginatedFrom::ExportFunction,
        executer_username: None,
        tally_session_id: None,
    };
    let ballot_images_renderer = BallotImagesTemplate::new(origins.clone());
    let report_type = if vvpat {
        ReportType::VVPAT
    } else {
        ReportType::BALLOT_IMAGES
    };

    let (user_tpl_document, ext_cfg, _) = if vvpat {
        crate::services::reports::vvpat::VvpatTemplate::new(origins)
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await
    } else {
        ballot_images_renderer
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await
    }
    .map_err(|e| anyhow!("Error providing the user template and extra config: {e:?}"))?;
    let stamp = configuration_stamp(
        hasura_transaction,
        tenant_id,
        election_event_id,
        // The ballot images span the event.
        None,
        &report_type,
        &user_tpl_document,
    )
    .await?;

    let ballot_imagest_system_template = ballot_images_renderer
        .get_system_template()
        .await
        .map_err(|e| anyhow!("Error getting the system template: {e:?}"))?;

    let ballot_images_extra_data = VelvetTemplateData {
        title: if vvpat {
            velvet::config::ballot_images_config::DEFAULT_VVPAT_TITLE.to_string()
        } else {
            VELVET_BALLOT_IMAGES_TEMPLATE_TITLE.to_string()
        },
        file_logo: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_LOGO_IMG
        ),
        file_qrcode_lib: format!(
            "{}/{}/{}",
            minio_endpoint_base, public_asset_path, PUBLIC_ASSETS_QRCODE_LIB
        ),
        public_bucket_url: Some(public_bucket_url(&minio_endpoint_base)),
    };

    let acm_key = get_acm_key_pair(hasura_transaction, &tenant_id, &election_event_id).await?;

    // The date helpers print in the event's zone with its timezone texts.
    let mut extra_data = serde_json::to_value(ballot_images_extra_data)?;
    if let serde_json::Value::Object(ref mut extra) = extra_data {
        let event =
            get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
        let elections = get_elections(hasura_transaction, tenant_id, election_event_id).await?;
        let (variables, election_zones) =
            report_time_zones(&event, &elections, &*load_i18n_defaults().await);
        extra.extend(variables);
        extra.insert(
            velvet::pipes::ballot_images::ELECTION_TIME_ZONES_VAR.to_string(),
            serde_json::to_value(election_zones)?,
        );
    }

    let ballot_images_pipe_config = PipeConfigBallotImages {
        template: user_tpl_document,
        system_template: ballot_imagest_system_template,
        extra_data,
        enable_pdfs: true,
        pdf_options: Some(ext_cfg.pdf_options),
        report_options: Some(ext_cfg.report_options),
        execution_annotations: Some(ballot_images_annotations(stamp.as_ref())),
        acm_key: Some(acm_key),
        configuration: stamp,
    };
    Ok(ballot_images_pipe_config)
}

/// The zones a run's reports print in (VOTE-LIFECYCLE): the event's
/// primary (`electionEventTimezone`, the run's variable) and each
/// election's own zone (its reports' `electionTimezone`).
pub fn report_time_zones(
    election_event: &ElectionEvent,
    elections: &[Election],
    i18n_defaults: &serde_json::Value,
) -> (
    serde_json::Map<String, serde_json::Value>,
    HashMap<String, String>,
) {
    let event_presentation = election_event.get_presentation().unwrap_or_else(|error| {
        warn!("Unreadable event presentation, reports print in UTC: {error:?}");
        None
    });
    let variables = template_time_variables(event_presentation.as_ref(), None, i18n_defaults);
    let election_zones = elections
        .iter()
        .map(|election| {
            (
                election.id.clone(),
                effective_time_zone(
                    event_presentation.as_ref(),
                    election.get_presentation().as_ref(),
                ),
            )
        })
        .collect();
    (variables, election_zones)
}

async fn build_reports_pipe_config(
    tally_session: &TallySession,
    minio_endpoint_base: String,
    public_asset_path: String,
    report_content_template: Option<String>,
    report_system_template: String,
    pdf_options: Option<PrintToPdfOptionsLocal>,
    tally_type: TallyType,
    stamp: Option<&ConfigurationStamp>,
    copies: Option<u32>,
    time_zones: (
        serde_json::Map<String, serde_json::Value>,
        HashMap<String, String>,
    ),
    report_title: Option<&str>,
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
        public_bucket_url: None,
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

    let execution_annotations = results_execution_annotations(
        get_date_and_time(),
        report_hash,
        tally_executer_username,
        stamp,
        report_title,
    );

    Ok(PipeConfigGenerateReports {
        enable_pdfs: false,
        report_content_template,
        execution_annotations,
        system_template: report_system_template,
        pdf_options,
        extra_data: serde_json::to_value(extra_data)?,
        tally_type: tally_type.clone(),
        tally_session_configuration: tally_session.configuration.clone(),
        template_variables: time_zones.0,
        election_time_zones: time_zones.1,
        copies,
        configuration: stamp.cloned(),
        tally_reports_policy: tally_session
            .configuration
            .as_ref()
            .and_then(|configuration| configuration.tally_reports_policy.clone()),
    })
}

/// The annotations the tally's results report renders with. The report
/// title (`report_options.report_title`, e.g. "Election Return") is added
/// only when set: velvet hashes the report data, annotations included, so
/// an unset title keeps the default output and its hashes unchanged.
fn results_execution_annotations(
    date_printed: String,
    report_hash: String,
    executer_username: String,
    stamp: Option<&ConfigurationStamp>,
    report_title: Option<&str>,
) -> HashMap<String, String> {
    let mut execution_annotations = HashMap::from([
        ("date_printed".to_string(), date_printed),
        ("report_hash".to_string(), report_hash),
        ("executer_username".to_string(), executer_username),
    ]);
    execution_annotations.extend(platform_execution_annotations());
    if let Some(stamp) = stamp {
        execution_annotations.extend(stamp_annotations(stamp));
    }
    insert_report_title(&mut execution_annotations, report_title);
    execution_annotations
}

#[instrument(skip_all, err)]
pub async fn create_config_file(
    base_tally_path: PathBuf,
    report_content_template: Option<String>,
    report_system_template: String,
    pdf_options: Option<PrintToPdfOptionsLocal>,
    tally_session: &TallySession,
    tally_type: TallyType,
    stamp: Option<&ConfigurationStamp>,
    copies: Option<u32>,
    time_zones: (
        serde_json::Map<String, serde_json::Value>,
        HashMap<String, String>,
    ),
    report_title: Option<&str>,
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
        minio_endpoint_base,
        public_asset_path,
        report_content_template,
        report_system_template,
        pdf_options,
        tally_type,
        stamp,
        copies,
        time_zones,
        report_title,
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
    report_title: Option<&str>,
) -> Result<State> {
    // Before anything is tallied: an event imported from a signed
    // configuration reports its results only with the template that
    // configuration approved.
    // A tally of one Post is that Post's report; any other spans the event.
    let tallied_post = match tally_session.election_ids.as_deref() {
        Some([post]) => Some(post.as_str()),
        _ => None,
    };
    let stamp = configuration_stamp(
        hasura_transaction,
        &election_event.tenant_id,
        &election_event.id,
        tallied_post,
        &tally_report_type(&tally_type),
        report_content_template.as_deref().unwrap_or_default(),
    )
    .await?;
    // The copies its reports are printed in are the report's: the Reports
    // step set them.
    let copies = get_report_copies(
        hasura_transaction,
        &election_event.tenant_id,
        &election_event.id,
        &tally_report_type(&tally_type),
    )
    .await?;

    let basic_areas: Vec<TreeNodeArea> = areas.iter().map(|area| area.into()).collect();
    let base_tally_path = tally_folder.path();
    // Several files per area-contest: minutes of work in a large event.
    run_in_place_cpu_bound(|| {
        prepare_tally_inputs(
            base_tally_path,
            area_contests,
            tally_sheets,
            tally_session,
            &tie_resolutions,
        )
    })?;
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

    let elections = export_elections(
        hasura_transaction,
        &election_event.tenant_id,
        &election_event.id,
    )
    .await?;
    create_config_file(
        base_tally_path.to_path_buf(),
        report_content_template,
        report_system_template,
        pdf_options,
        tally_session,
        tally_type,
        stamp.as_ref(),
        copies,
        report_time_zones(election_event, &elections, &*load_i18n_defaults().await),
        report_title,
    )
    .await?;
    call_velvet(tally_folder, "decode-ballots").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::{BallotStyle, TallyReportsPolicy, VotingStatusChannel};
    use sequent_core::ballot_codec::vec::encode_vec_to_array;
    use sequent_core::types::ceremonies::TieBreakingMethod;
    use sequent_core::types::scheduled_event::{CronConfig, EventProcessors};
    use sequent_core::types::tally_sheets::{AreaContestResults, TallySheetStatus};
    use serde_json::json;
    use std::collections::BTreeMap;
    use velvet::fixtures::ballot_styles::get_ballot_style_1;
    use velvet::pipes::pipe_inputs::{ElectionConfig, MALFORMED_PLAINTEXT_LINE};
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

    /// A plaintext that does not decode still takes its place in the ballots
    /// file, so the file keeps one line per decrypted plaintext.
    #[test]
    fn decode_plaintexts_to_biguints_keeps_one_line_per_plaintext() {
        let valid = encode_vec_to_array(&vec![5]).expect("plaintext should encode");
        let oversized_length = [0xFF; 30];

        let lines = decode_plaintexts_to_biguints(&[valid, oversized_length], &Contest::default());

        assert_eq!(
            lines,
            vec!["5".to_string(), MALFORMED_PLAINTEXT_LINE.to_string()]
        );
    }

    /// An unset (or blank) report title leaves the results annotations, and
    /// so the hashed report data, exactly as before; a set one is added.
    #[test]
    fn unset_report_title_leaves_results_annotations_unchanged() {
        let annotations = |title: Option<&str>| {
            results_execution_annotations(
                "2026-12-04".to_string(),
                "hash".to_string(),
                "admin".to_string(),
                None,
                title,
            )
        };
        let mut expected = HashMap::from([
            ("date_printed".to_string(), "2026-12-04".to_string()),
            ("report_hash".to_string(), "hash".to_string()),
            ("executer_username".to_string(), "admin".to_string()),
        ]);
        expected.extend(platform_execution_annotations());

        assert_eq!(annotations(None), expected);
        assert_eq!(annotations(Some("   ")), expected);

        let titled = annotations(Some(" Election Return "));
        assert_eq!(
            titled.get("report_title").map(String::as_str),
            Some("Election Return")
        );
        let mut untitled = titled.clone();
        untitled.remove("report_title");
        assert_eq!(untitled, expected);
    }

    /// Ballot images resolve candidate photo urls against the public bucket.
    #[test]
    fn candidate_photos_resolve_against_the_public_bucket_root() {
        assert_eq!(
            public_bucket_url("http://minio:9000/public"),
            "http://minio:9000/public/"
        );
        assert_eq!(
            public_bucket_url("http://minio:9000/public/"),
            "http://minio:9000/public/"
        );
        let extra = serde_json::to_value(VelvetTemplateData {
            title: String::new(),
            file_logo: String::new(),
            file_qrcode_lib: String::new(),
            public_bucket_url: None,
        })
        .unwrap();
        assert!(extra.get("public_bucket_url").is_none());
    }

    fn area_contest_of(
        plaintexts: Vec<[u8; 30]>,
        contest: &Contest,
        ballot_style: &BallotStyle,
        area: &Area,
    ) -> AreaContestDataType {
        AreaContestDataType {
            plaintexts,
            contest: Arc::new(contest.clone()),
            ballot_style: Arc::new(ballot_style.clone().into()),
            eligible_voters: 4,
            area: Arc::new(area.clone()),
            auditable_votes: 0,
            votes_by_channel: None,
        }
    }

    fn ballot_styles_of(config: &ElectionConfig) -> Vec<BallotStyle> {
        config.ballot_styles.to_ballot_styles()
    }

    fn event_area(
        election_event: &ElectionEvent,
        name: Option<&str>,
        parent: Option<&Area>,
    ) -> Area {
        Area {
            id: Uuid::new_v4().to_string(),
            tenant_id: election_event.tenant_id.clone(),
            election_event_id: election_event.id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: name.map(str::to_string),
            description: None,
            r#type: None,
            parent_id: parent.map(|parent| parent.id.clone()),
            presentation: None,
        }
    }

    fn empty_election_event() -> ElectionEvent {
        ElectionEvent {
            id: Uuid::new_v4().to_string(),
            created_at: None,
            updated_at: None,
            labels: None,
            annotations: None,
            tenant_id: Uuid::new_v4().to_string(),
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
        }
    }

    fn event_election(election_event: &ElectionEvent, id: &Uuid) -> Election {
        Election {
            id: id.to_string(),
            tenant_id: election_event.tenant_id.clone(),
            election_event_id: election_event.id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            description: None,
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

    fn event_tally_session(
        election_event: &ElectionEvent,
        contest_encryption_policy: ContestEncryptionPolicy,
    ) -> TallySession {
        TallySession {
            id: Uuid::new_v4().to_string(),
            tenant_id: election_event.tenant_id.clone(),
            election_event_id: election_event.id.clone(),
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
                contest_encryption_policy: Some(contest_encryption_policy),
                ..Default::default()
            }),
            tally_type: None,
            permission_label: None,
        }
    }

    fn approved_sheet(
        election_event: &ElectionEvent,
        area: &Area,
        contest: &Contest,
        content: Option<AreaContestResults>,
    ) -> TallySheet {
        TallySheet {
            id: Uuid::new_v4().to_string(),
            tenant_id: election_event.tenant_id.clone(),
            election_event_id: election_event.id.clone(),
            election_id: contest.election_id.clone(),
            contest_id: contest.id.clone(),
            area_id: area.id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content,
            channel: Some("PAPER".to_string()),
            deleted_at: None,
            created_by_user_id: "user".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 1,
            import_id: None,
        }
    }

    fn sheet_content(area: &Area, contest: &Contest) -> AreaContestResults {
        AreaContestResults {
            area_id: area.id.clone(),
            contest_id: contest.id.clone(),
            total_votes: Some(3),
            ..Default::default()
        }
    }

    /// An election config as velvet reads it, with the ballot style each area
    /// is counted with: the first of its area.
    fn read_election_config(text: &str) -> serde_json::Value {
        let config: ElectionConfig = serde_json::from_str(text).unwrap();
        let mut styles = BTreeMap::new();
        for ballot_style in ballot_styles_of(&config) {
            styles
                .entry(ballot_style.area_id.clone())
                .or_insert_with(|| serde_json::to_value(&ballot_style).unwrap());
        }
        let mut config = serde_json::to_value(&config).unwrap();
        config["ballot_styles"] = json!(styles);
        config
    }

    /// Every file under `base` by its path, and every empty folder as null.
    fn read_inputs(base: &Path) -> BTreeMap<String, serde_json::Value> {
        WalkDir::new(base)
            .into_iter()
            .filter_map(|entry| {
                let entry = entry.unwrap();
                let path = entry.path();
                let name = path.strip_prefix(base).unwrap().display().to_string();
                let content = if entry.file_type().is_dir() {
                    if fs::read_dir(path).unwrap().next().is_some() {
                        return None;
                    }
                    serde_json::Value::Null
                } else {
                    let text = fs::read_to_string(path).unwrap();
                    match path.file_name().and_then(|name| name.to_str()) {
                        Some("ballots.csv") => json!(text),
                        Some("election-config.json") => read_election_config(&text),
                        _ => serde_json::from_str(&text).unwrap(),
                    }
                };
                Some((name, content))
            })
            .collect()
    }

    /// The files velvet counts a small event from, each spelled out from the
    /// event it was written from: an election with two areas, one under the
    /// other, a contest that is acclaimed, and an election that the event's
    /// list doesn't have.
    #[test]
    fn velvet_reads_the_event_from_the_files_of_its_tally() {
        let mut election_event = empty_election_event();
        election_event.annotations = Some(json!({"event-key": "event value"}));
        let tenant = Uuid::parse_str(&election_event.tenant_id).unwrap();
        let event = Uuid::parse_str(&election_event.id).unwrap();
        let [listed, unlisted] = [Uuid::new_v4(), Uuid::new_v4()];
        let mut north = event_area(&election_event, Some("North"), None);
        north.annotations = Some(json!({"area-key": "area value"}));
        let south = event_area(&election_event, None, Some(&north));
        let style = |election: &Uuid, area: &Area| {
            get_ballot_style_1(
                &tenant,
                &event,
                election,
                &Uuid::parse_str(&area.id).unwrap(),
            )
        };
        let mut north_style = style(&listed, &north);
        let president = north_style.contests[0].clone();
        let mayor = Contest {
            id: Uuid::new_v4().to_string(),
            is_acclaimed: Some(true),
            ..president.clone()
        };
        north_style.contests.push(mayor.clone());
        // The southern area's ballots were published later, with another name.
        let mut south_style = style(&listed, &south);
        let renamed_president = Contest {
            name: Some("Renamed".to_string()),
            ..president.clone()
        };
        south_style.contests = vec![renamed_president.clone()];
        let unlisted_style = style(&unlisted, &south);
        let council = unlisted_style.contests[0].clone();
        let plaintext = |value: u8| encode_vec_to_array(&vec![value]).unwrap();
        let area_contests = vec![
            AreaContestDataType {
                eligible_voters: 12,
                auditable_votes: 1,
                votes_by_channel: Some(VotesByChannel::from([(
                    VotingStatusChannel::ONLINE.into(),
                    3,
                )])),
                ..area_contest_of(
                    vec![plaintext(5), [0xFF; 30], plaintext(7)],
                    &president,
                    &north_style,
                    &north,
                )
            },
            area_contest_of(vec![plaintext(9)], &renamed_president, &south_style, &south),
            area_contest_of(vec![], &council, &unlisted_style, &south),
            // Nobody votes in it, whatever the area contest says.
            AreaContestDataType {
                auditable_votes: 2,
                votes_by_channel: Some(VotesByChannel::from([(
                    VotingStatusChannel::ONLINE.into(),
                    0,
                )])),
                ..area_contest_of(vec![], &mayor, &north_style, &north)
            },
        ];
        let north_sheet = approved_sheet(
            &election_event,
            &north,
            &president,
            Some(sheet_content(&north, &president)),
        );
        let south_sheet = approved_sheet(
            &election_event,
            &south,
            &president,
            Some(sheet_content(&south, &president)),
        );
        let tally_sheets = vec![
            north_sheet.clone(),
            approved_sheet(&election_event, &north, &president, None),
            approved_sheet(
                &election_event,
                &north,
                &mayor,
                Some(sheet_content(&north, &mayor)),
            ),
            south_sheet.clone(),
        ];
        let resolutions = vec![TallySessionResolutionData {
            round_number: Some(1),
            tied_candidate_ids: vec!["a".to_string(), "b".to_string()],
            vote_count: 3,
            method_used: TieBreakingMethod::Random,
            resolved_by_candidate_id: Some("a".to_string()),
        }];
        let presentation = json!({"i18n": {"en": {"name": "General", "alias": "GE"}}});
        let elections = HashMap::from([(
            listed.to_string(),
            Election {
                annotations: Some(json!({"election-key": "election value"})),
                description: Some("The general election".to_string()),
                presentation: Some(presentation.clone()),
                ..event_election(&election_event, &listed)
            },
        )]);
        let scheduled = |event_processor: EventProcessors, date: &str| ScheduledEvent {
            id: Uuid::new_v4().to_string(),
            tenant_id: Some(election_event.tenant_id.clone()),
            election_event_id: Some(election_event.id.clone()),
            created_at: None,
            stopped_at: None,
            archived_at: None,
            labels: None,
            annotations: None,
            event_processor: Some(event_processor),
            cron_config: Some(CronConfig {
                scheduled_date: Some(date.to_string()),
                ..Default::default()
            }),
            event_payload: Some(json!({"election_id": listed})),
            task_id: None,
        };
        let scheduled_events = vec![
            scheduled(EventProcessors::START_VOTING_PERIOD, "2026-11-03T08:00:00Z"),
            scheduled(EventProcessors::END_VOTING_PERIOD, "2026-11-03T20:00:00Z"),
        ];
        // The signed close replaces the scheduled one.
        let close = DisplayVotingClose {
            scheduled_at: Some("2026-11-03T19:00:00Z".to_string()),
            timezone: Some("Europe/Madrid".to_string()),
        };
        let closes = HashMap::from([
            (listed.to_string(), close.clone()),
            (unlisted.to_string(), close),
        ]);
        let cast_votes = vec![ElectionCastVotes {
            election_id: listed.to_string(),
            census: 16,
            cast_votes: 4,
        }];
        let areas: Vec<TreeNodeArea> = vec![(&north).into(), (&south).into()];

        let area_nodes = json!([
            {
                "id": north.id, "tenant_id": tenant, "election_event_id": event,
                "annotations": {"area-key": "area value"}, "parent_id": null
            },
            {
                "id": south.id, "tenant_id": tenant, "election_event_id": event,
                "annotations": null, "parent_id": north.id
            },
        ]);
        let listed_config = json!({
            "id": listed,
            "name": "General",
            "alias": "GE",
            "description": "The general election",
            "annotations": {"election-key": "election value"},
            "election_event_annotations": {"event-key": "event value"},
            "tenant_id": tenant,
            "election_event_id": event,
            "census": 16,
            "total_votes": 4,
            "ballot_styles": {&north.id: north_style, &south.id: south_style},
            "areas": area_nodes,
            "dates": {
                "first_started_at": null,
                "last_started_at": null,
                "first_paused_at": null,
                "last_paused_at": null,
                "first_stopped_at": null,
                "last_stopped_at": null,
                "scheduled_event_dates": {
                    "START_VOTING_PERIOD": {
                        "scheduled_at": "2026-11-03T08:00:00Z", "stopped_at": "-"
                    },
                    "END_VOTING_PERIOD": {
                        "scheduled_at": "2026-11-03T19:00:00Z", "stopped_at": "-",
                        "timezone": "Europe/Madrid"
                    },
                },
            },
            "presentation":
                serde_json::from_value::<ElectionPresentation>(presentation).unwrap(),
        });
        let unlisted_config = json!({
            "id": unlisted,
            "name": "",
            "alias": "",
            "description": "",
            "annotations": {},
            "election_event_annotations": {"event-key": "event value"},
            "tenant_id": tenant,
            "election_event_id": event,
            "census": 0,
            "total_votes": 0,
            "ballot_styles": {&south.id: unlisted_style},
            "areas": area_nodes,
            "dates": null,
            "presentation": null,
        });
        // The contest is counted as its last area contest has it.
        let mut president_config = serde_json::to_value(&renamed_president).unwrap();
        president_config["annotations"] =
            json!({"tie_resolutions": serde_json::to_string(&resolutions).unwrap()});
        let area_config = |area: &Area, name: &str, election: &Uuid, census: u64| {
            json!({
                "id": area.id, "name": name, "tenant_id": tenant, "election_event_id": event,
                "election_id": election, "census": census, "parent_id": area.parent_id,
                "auditable_votes": 0
            })
        };
        let mut north_president = area_config(&north, "North", &listed, 12);
        north_president["auditable_votes"] = json!(1);
        north_president["votes_by_channel"] = json!({"ONLINE": 3});

        let config_dir = format!("input/{DEFAULT_DIR_CONFIGS}");
        let ballots_dir = format!("input/{DEFAULT_DIR_BALLOTS}");
        let sheets_dir = format!("input/{DEFAULT_DIR_TALLY_SHEETS}");
        let north_president_dir = format!(
            "election__{listed}/contest__{}/area__{}",
            president.id, north.id
        );
        let south_president_dir = format!(
            "election__{listed}/contest__{}/area__{}",
            president.id, south.id
        );
        let north_mayor_dir = format!(
            "election__{listed}/contest__{}/area__{}",
            mayor.id, north.id
        );
        let south_council_dir = format!(
            "election__{unlisted}/contest__{}/area__{}",
            council.id, south.id
        );
        let shared_files = BTreeMap::from([
            (
                format!("{config_dir}/election__{listed}/election-config.json"),
                listed_config,
            ),
            (
                format!("{config_dir}/election__{unlisted}/election-config.json"),
                unlisted_config,
            ),
            (
                format!(
                    "{config_dir}/election__{listed}/contest__{}/contest-config.json",
                    president.id
                ),
                president_config,
            ),
            (
                format!(
                    "{config_dir}/election__{listed}/contest__{}/contest-config.json",
                    mayor.id
                ),
                json!(mayor),
            ),
            (
                format!(
                    "{config_dir}/election__{unlisted}/contest__{}/contest-config.json",
                    council.id
                ),
                json!(council),
            ),
            (
                format!("{config_dir}/{north_president_dir}/area-config.json"),
                north_president,
            ),
            (
                format!("{config_dir}/{south_president_dir}/area-config.json"),
                area_config(&south, "", &listed, 4),
            ),
            (
                format!("{config_dir}/{north_mayor_dir}/area-config.json"),
                area_config(&north, "North", &listed, 0),
            ),
            (
                format!("{config_dir}/{south_council_dir}/area-config.json"),
                area_config(&south, "", &unlisted, 4),
            ),
            (
                format!(
                    "{sheets_dir}/{north_president_dir}/tally_sheet__{}/tally-sheet.json",
                    north_sheet.id
                ),
                json!(north_sheet),
            ),
            (
                format!(
                    "{sheets_dir}/{south_president_dir}/tally_sheet__{}/tally-sheet.json",
                    south_sheet.id
                ),
                json!(south_sheet),
            ),
        ]);
        let north_ballots = json!(format!("5\n{MALFORMED_PLAINTEXT_LINE}\n7"));
        let ballots_of = |policy: &ContestEncryptionPolicy| match policy {
            ContestEncryptionPolicy::SINGLE_CONTEST => vec![
                (
                    format!("{ballots_dir}/{north_president_dir}/ballots.csv"),
                    north_ballots.clone(),
                ),
                (
                    format!("{ballots_dir}/{south_president_dir}/ballots.csv"),
                    json!("9"),
                ),
                (
                    format!("{ballots_dir}/{north_mayor_dir}/ballots.csv"),
                    json!(""),
                ),
                (
                    format!("{ballots_dir}/{south_council_dir}/ballots.csv"),
                    json!(""),
                ),
            ],
            // One ballot of all the contests of an area, in one file.
            ContestEncryptionPolicy::MULTIPLE_CONTESTS => vec![
                (
                    format!(
                        "{ballots_dir}/election__{listed}/area__{}/ballots.csv",
                        north.id
                    ),
                    north_ballots.clone(),
                ),
                (
                    format!(
                        "{ballots_dir}/election__{listed}/area__{}/ballots.csv",
                        south.id
                    ),
                    json!("9"),
                ),
                (
                    format!(
                        "{ballots_dir}/election__{unlisted}/area__{}/ballots.csv",
                        south.id
                    ),
                    json!(""),
                ),
                (
                    format!("{ballots_dir}/{north_president_dir}"),
                    serde_json::Value::Null,
                ),
                (
                    format!("{ballots_dir}/{south_president_dir}"),
                    serde_json::Value::Null,
                ),
                (
                    format!("{ballots_dir}/{north_mayor_dir}"),
                    serde_json::Value::Null,
                ),
                (
                    format!("{ballots_dir}/{south_council_dir}"),
                    serde_json::Value::Null,
                ),
            ],
        };

        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let dir = tempfile::tempdir().unwrap();
            prepare_tally_inputs(
                dir.path(),
                &area_contests,
                &tally_sheets,
                &event_tally_session(&election_event, policy.clone()),
                &HashMap::from([(president.id.clone(), resolutions.clone())]),
            )
            .unwrap();
            create_election_configs_blocking(
                dir.path(),
                collect_election_ballot_styles(&area_contests),
                &cast_votes,
                &scheduled_events,
                &elections,
                &closes,
                &areas,
                "en",
                &election_event,
            )
            .unwrap();

            let mut expected = shared_files.clone();
            expected.extend(ballots_of(&policy));
            assert_eq!(read_inputs(dir.path()), expected, "{policy:?}");
        }
    }

    /// `per_election` area contests of each election, the elections
    /// interleaved. Every third one is a second contest of the area before
    /// it, with the same ballot style.
    fn area_contests_of(
        election_event: &ElectionEvent,
        election_ids: &[Uuid],
        per_election: usize,
    ) -> Vec<AreaContestDataType> {
        let tenant = Uuid::parse_str(&election_event.tenant_id).unwrap();
        let event = Uuid::parse_str(&election_event.id).unwrap();
        let templates: Vec<BallotStyle> = election_ids
            .iter()
            .map(|election| get_ballot_style_1(&tenant, &event, election, &Uuid::nil()))
            .collect();
        let mut area_contests: Vec<AreaContestDataType> = vec![];
        for index in 0..per_election {
            for template in &templates {
                if index % 3 == 2 {
                    let previous = area_contests[area_contests.len() - templates.len()].clone();
                    area_contests.push(previous);
                    continue;
                }
                let area = event_area(election_event, None, None);
                let ballot_style = BallotStyle {
                    id: Uuid::new_v4().to_string(),
                    area_id: area.id.clone(),
                    ..template.clone()
                };
                area_contests.push(area_contest_of(
                    vec![],
                    &template.contests[0],
                    &ballot_style,
                    &area,
                ));
            }
        }
        area_contests
    }

    /// The bytes of each election's config, in the order of `election_ids`.
    fn write_election_configs(
        election_event: &ElectionEvent,
        election_ids: &[Uuid],
        area_contests: &[AreaContestDataType],
        elections: &HashMap<String, Election>,
    ) -> Vec<Vec<u8>> {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = |election_id: &Uuid| {
            dir.path().join(format!(
                "input/{DEFAULT_DIR_CONFIGS}/election__{election_id}"
            ))
        };
        for election_id in election_ids {
            fs::create_dir_all(config_dir(election_id)).unwrap();
        }
        let areas: Vec<TreeNodeArea> = area_contests
            .iter()
            .map(|area_contest| (&*area_contest.area).into())
            .collect();
        create_election_configs_blocking(
            dir.path(),
            collect_election_ballot_styles(area_contests),
            &[],
            &vec![],
            elections,
            &HashMap::new(),
            &areas,
            "en",
            election_event,
        )
        .unwrap();
        election_ids
            .iter()
            .map(|election_id| {
                fs::read(config_dir(election_id).join("election-config.json")).unwrap()
            })
            .collect()
    }

    /// The database returns the area contests in an order that changes
    /// between runs, and a hash map has an order of its own.
    #[test]
    fn election_configs_have_the_same_bytes_in_whatever_order_their_input_comes() {
        let keys: Vec<String> = (0..12).map(|index| format!("key-{index}")).collect();
        let annotations: serde_json::Value = keys
            .iter()
            .map(|key| (key.clone(), json!(format!("value of {key}"))))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let mut election_event = empty_election_event();
        election_event.annotations = Some(annotations.clone());
        let election_ids = [Uuid::new_v4(), Uuid::new_v4()];
        let elections: HashMap<String, Election> = election_ids
            .iter()
            .map(|id| {
                let election = Election {
                    annotations: Some(annotations.clone()),
                    ..event_election(&election_event, id)
                };
                (id.to_string(), election)
            })
            .collect();
        // Each style with its contests' translations in a new map.
        let translated = |area_contests: &[AreaContestDataType]| -> Vec<AreaContestDataType> {
            area_contests
                .iter()
                .map(|area_contest| {
                    let mut style = area_contest.ballot_style.to_ballot_style();
                    for contest in &mut style.contests {
                        contest.name_i18n = Some(
                            keys.iter()
                                .map(|key| (key.clone(), Some(format!("name in {key}"))))
                                .collect(),
                        );
                    }
                    AreaContestDataType {
                        ballot_style: Arc::new(style.into()),
                        ..area_contest.clone()
                    }
                })
                .collect()
        };
        let area_contests = area_contests_of(&election_event, &election_ids, 30);
        let (even, odd): (Vec<_>, Vec<_>) = area_contests
            .iter()
            .rev()
            .cloned()
            .enumerate()
            .partition(|(index, _)| index % 2 == 0);
        let shuffled: Vec<AreaContestDataType> = even
            .into_iter()
            .chain(odd)
            .map(|(_, area_contest)| area_contest)
            .collect();
        // The area tree is read from the database on its own, sorted.
        let write = |area_contests: Vec<AreaContestDataType>| -> Vec<String> {
            write_election_configs(&election_event, &election_ids, &area_contests, &elections)
                .into_iter()
                .map(|config| {
                    let mut config = String::from_utf8(config).unwrap();
                    let areas = config.find(r#","areas":"#).unwrap();
                    let dates = config.find(r#","dates":"#).unwrap();
                    config.replace_range(areas..dates, "");
                    config
                })
                .collect()
        };

        let first = write(translated(&area_contests));
        let second = write(translated(&shuffled));

        assert_eq!(first, second);
        // The 30 area contests of an election are of 20 areas, each with one
        // ballot style, listed by area id.
        let config: ElectionConfig = serde_json::from_slice(
            &write_election_configs(&election_event, &election_ids, &shuffled, &elections)[0],
        )
        .unwrap();
        let area_ids: Vec<String> = ballot_styles_of(&config)
            .into_iter()
            .map(|ballot_style| ballot_style.area_id)
            .collect();
        assert_eq!(area_ids.len(), 20);
        assert!(area_ids.windows(2).all(|pair| pair[0] < pair[1]));
    }

    /// Velvet looks a ballot style up by its area, and the first one counts:
    /// for the area's weight and tally operation, and for how its
    /// multi-contest ballots are encoded. It must find the style it would
    /// find in a list with a copy per area contest, also for an area with two
    /// different ones.
    #[test]
    fn listing_each_ballot_style_once_keeps_the_one_an_area_is_counted_with() {
        use sequent_core::types::ceremonies::CountingAlgType;
        use velvet::pipes::do_tally::counting_algorithm::utils::AreaBallotStyles;

        let election_event = empty_election_event();
        let areas: Vec<Area> = (0..4)
            .map(|_| event_area(&election_event, None, None))
            .collect();
        let template = get_ballot_style_1(
            &Uuid::parse_str(&election_event.tenant_id).unwrap(),
            &Uuid::parse_str(&election_event.id).unwrap(),
            &Uuid::new_v4(),
            &Uuid::nil(),
        );
        let style = |area: &Area, weight: u64, tally_operation: &str| BallotStyle {
            id: Uuid::new_v4().to_string(),
            area_id: area.id.clone(),
            area_annotations: Some(
                serde_json::from_value(
                    json!({"weight": weight, "tally_operation": tally_operation}),
                )
                .unwrap(),
            ),
            ..template.clone()
        };
        let styles = [
            (0, style(&areas[0], 2, "aggregate-results")),
            (1, style(&areas[1], 3, "process-ballots-all")),
            (0, style(&areas[0], 7, "process-ballots-all")),
            (2, style(&areas[2], 5, "aggregate-results")),
        ];
        // Several contests per area, the styles interleaved.
        let listed: Vec<&(usize, BallotStyle)> = [0, 0, 1, 2, 0, 1, 3, 2, 3, 3, 0]
            .into_iter()
            .map(|index: usize| &styles[index])
            .collect();
        let area_contests: Vec<AreaContestDataType> = listed
            .iter()
            .map(|(area, style)| area_contest_of(vec![], &style.contests[0], style, &areas[*area]))
            .collect();

        let collected = collect_election_ballot_styles(&area_contests);

        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].ballot_styles.len(), styles.len());
        let once = shared_ballot_styles(&collected[0].ballot_styles);
        let repeated: SharedBallotStyles = listed.iter().map(|(_, style)| style).collect();
        let first_of = |styles: &SharedBallotStyles, area: &Area| {
            styles
                .to_ballot_styles()
                .into_iter()
                .find(|style| style.area_id == area.id)
        };
        assert_eq!(first_of(&once, &areas[0]).as_ref(), Some(&styles[0].1));
        let [once_by_area, repeated_by_area] = [&once, &repeated].map(AreaBallotStyles::new);
        // The last area has no ballot style.
        for area in &areas {
            assert_eq!(first_of(&once, area), first_of(&repeated, area));
            let area_id = Uuid::parse_str(&area.id).unwrap();
            assert_eq!(
                once_by_area.weight(&area_id),
                repeated_by_area.weight(&area_id)
            );
            for counting_algorithm in [
                CountingAlgType::PluralityAtLarge,
                CountingAlgType::InstantRunoff,
            ] {
                assert_eq!(
                    once_by_area.tally_operation(counting_algorithm, &area_id),
                    repeated_by_area.tally_operation(counting_algorithm, &area_id)
                );
            }
        }
    }

    /// A copy of the election's config per area contest takes hours at this
    /// size, and a whole ballot style per area makes a file of gigabytes.
    #[test]
    fn an_election_config_grows_by_a_few_fields_per_area() {
        const MAX_BYTES_PER_AREA: usize = 400;

        let election_event = empty_election_event();
        let election_ids = [Uuid::new_v4()];
        let area_contests = area_contests_of(&election_event, &election_ids, 15_000);

        let started = std::time::Instant::now();
        let written = write_election_configs(
            &election_event,
            &election_ids,
            &area_contests,
            &HashMap::new(),
        );
        let elapsed = started.elapsed();

        let config: ElectionConfig = serde_json::from_slice(&written[0]).unwrap();
        assert_eq!(config.ballot_styles.len(), 10_000);
        assert_eq!(config.ballot_styles.shared_count(), 1);
        assert_eq!(config.ballot_styles.contest_count(), 1);
        let areas = serde_json::to_vec(&config.areas).unwrap().len();
        let per_area = (written[0].len() - areas) / config.ballot_styles.len();
        assert!(per_area < MAX_BYTES_PER_AREA, "{per_area} bytes per area");
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }

    /// The report pipe prints the reports the tally session was created with.
    #[tokio::test]
    async fn the_reports_policy_of_the_session_reaches_the_report_pipe() {
        let election_event = empty_election_event();
        for tally_reports_policy in [None, Some(TallyReportsPolicy::NO_AREA_REPORTS)] {
            let mut tally_session =
                event_tally_session(&election_event, ContestEncryptionPolicy::SINGLE_CONTEST);
            tally_session.annotations = Some(json!({}));
            tally_session.configuration = Some(TallySessionConfiguration {
                tally_reports_policy: tally_reports_policy.clone(),
                ..Default::default()
            });

            let config = build_reports_pipe_config(
                &tally_session,
                String::new(),
                String::new(),
                None,
                String::new(),
                None,
                TallyType::ELECTORAL_RESULTS,
                None,
                None,
                Default::default(),
                None,
            )
            .await
            .unwrap();

            assert_eq!(config.tally_reports_policy, tally_reports_policy);
        }
    }
}
