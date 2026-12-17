// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::area::{get_areas_by_ids, get_event_areas};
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
use crate::services::consolidation::acm_json::get_acm_key_pair;
use crate::services::database::get_hasura_pool;
use crate::services::election_dates::{apply_display_voting_close, get_election_dates};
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
    BallotStyle, Contest, ContestEncryptionPolicy, DecodedBallotsInclusionPolicy,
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
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempPath};
use tokio::runtime::Handle;
use tokio::task;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;
use velvet::cli::state::State;
use velvet::cli::CliRun;
use velvet::config::ballot_images_config::PipeConfigBallotImages;
use velvet::config::generate_reports::PipeConfigGenerateReports;
use velvet::pipes::do_tally::lot::{LotTie, OUTPUT_LOT_FILE};
use velvet::pipes::do_tally::PipeConfigDoTally;
use velvet::pipes::generate_db::{PipeConfigGenerateDatabase, DATABASE_FILENAME};
use velvet::pipes::pipe_inputs::{AreaConfig, ElectionConfig};
use velvet::pipes::pipe_inputs::{
    DEFAULT_DIR_BALLOTS, DEFAULT_DIR_CONFIGS, DEFAULT_DIR_DATABASE, DEFAULT_DIR_TALLY_SHEETS,
};
use velvet::pipes::pipe_name::{PipeName, PipeNameOutputDir};

#[derive(Debug, Clone)]
pub struct AreaContestDataType {
    pub plaintexts: Vec<[u8; 30]>,
    pub contest: Contest,
    pub ballot_style: BallotStyle,
    pub eligible_voters: u64,
    pub area: Area,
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

#[instrument(skip_all, err)]
pub fn prepare_tally_for_area_contest(
    base_tempdir: PathBuf,
    area_contest: &AreaContestDataType,
    tally_sheets: &HashMap<(String, String), Vec<TallySheet>>,
    tally_session: &TallySession,
    contest_tie_resolutions: Option<&Vec<TallySessionResolutionData>>,
) -> Result<()> {
    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    let area_id = area_contest.area.id.clone();
    let contest_id = area_contest.contest.id.clone();
    let relevant_sheets = tally_sheets
        .get(&(area_id.clone(), contest_id.clone()))
        .map(|val| val.clone())
        .unwrap_or(vec![]);
    let election_id = area_contest.contest.election_id.clone();

    let biguit_ballots =
        decode_plaintexts_to_biguints(&area_contest.plaintexts, &area_contest.contest);

    let velvet_input_dir = base_tempdir.join("input");
    let _velvet_output_dir = base_tempdir.join("output");

    //// create ballots
    let ballots_path = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_BALLOTS}/election__{election_id}/contest__{contest_id}/area__{area_id}"
    ));
    fs::create_dir_all(&ballots_path)?;

    if ContestEncryptionPolicy::SINGLE_CONTEST == contest_encryption_policy {
        let csv_ballots_path = ballots_path.join("ballots.csv");
        let mut csv_ballots_file = File::create(&csv_ballots_path)?;
        let buffer = biguit_ballots.join("\n").into_bytes();

        csv_ballots_file.write_all(&buffer)?;
    } else if ContestEncryptionPolicy::MULTIPLE_CONTESTS == contest_encryption_policy {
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
    let area_config_path: PathBuf = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_CONFIGS}/election__{election_id}/contest__{contest_id}/area__{area_id}/area-config.json"
    ));

    // Nobody votes in an acclaimed contest, so it reports no participation at
    // all. Reporting the electorate here would print it as a 0% turnout
    // contest, and the per-channel counts of the surrounding election would
    // not add up to its (zero) participation total, which the tally rejects.
    let is_acclaimed = area_contest.contest.is_acclaimed();

    let area_config = AreaConfig {
        id: parse_uuid_v4(&area_id)?,
        name: area_contest.area.name.clone().unwrap_or("".into()),
        tenant_id: parse_uuid_v4(&area_contest.contest.tenant_id)?,
        election_event_id: parse_uuid_v4(&area_contest.contest.election_event_id)?,
        election_id: parse_uuid_v4(&election_id)?,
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
            .clone()
            .map(|parent_id| parse_uuid_v4(&parent_id))
            .transpose()?,
    };
    let mut area_config_file = fs::File::create(area_config_path)?;
    writeln!(area_config_file, "{}", serde_json::to_string(&area_config)?)?;

    //// create contest config file
    let contest_config_path: PathBuf = velvet_input_dir.join(format!(
        "{DEFAULT_DIR_CONFIGS}/election__{election_id}/contest__{contest_id}/contest-config.json"
    ));
    let mut contest_config_file = fs::File::create(contest_config_path)?;

    // Prepare contest data, potentially injecting tie resolution
    let mut contest = area_contest.contest.clone();
    let empty_resolutions = vec![];
    Contest::insert_tie_resolutions(
        &mut contest,
        contest_tie_resolutions.unwrap_or(&empty_resolutions),
    )?;

    writeln!(contest_config_file, "{}", serde_json::to_string(&contest)?)?;

    //// create tally sheets files
    // An acclaimed contest reports no votes from any channel, so a tally
    // sheet left over for it is not counted.
    if !is_acclaimed && relevant_sheets.len() > 0 {
        for tally_sheet in relevant_sheets {
            let Some(content) = tally_sheet.content.clone() else {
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

#[instrument(skip_all, err)]
pub fn create_election_configs_blocking(
    base_tempdir: PathBuf,
    area_contests: &Vec<AreaContestDataType>,
    cast_votes_count: &Vec<ElectionCastVotes>,
    scheduled_events: &Vec<ScheduledEvent>,
    elections_single_map: HashMap<String, Election>,
    authoritative_closes: HashMap<String, DisplayVotingClose>,
    areas: Vec<TreeNodeArea>,
    default_lang: String,
    election_event: ElectionEvent,
) -> Result<()> {
    let mut elections_map: HashMap<String, ElectionConfig> = HashMap::new();

    let election_event_annotations: HashMap<String, String> = election_event
        .annotations
        .clone()
        .map(|annotations| deserialize_value(annotations).unwrap_or(Default::default()))
        .unwrap_or(Default::default());
    for area_contest in area_contests {
        let election_id = area_contest.contest.election_id.clone();
        let election_event_id = area_contest.contest.election_event_id.clone();
        let tenant_id = area_contest.contest.tenant_id.clone();

        let election_opt = elections_single_map.get(&election_id);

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
            .find(|data| data.election_id == election_id);

        let election_dates = if let Some(election) = election_opt {
            let mut dates = get_election_dates(&election, scheduled_events.clone())
                .map_err(|e| anyhow::anyhow!("Error getting election dates {e}"))?;
            apply_display_voting_close(&mut dates, authoritative_closes.get(&election.id));
            Some(dates)
        } else {
            None
        };

        let mut velvet_election: ElectionConfig = match elections_map.get(&election_id) {
            Some(election) => election.clone(),
            None => ElectionConfig {
                id: parse_uuid_v4(&election_id)?,
                name: election_name_opt.unwrap_or("".to_string()),
                alias: election_alias_otp.unwrap_or("".to_string()),
                description: election_description,
                annotations: election_annotations.clone(),
                election_event_annotations: election_event_annotations.clone(),
                dates: election_dates,
                tenant_id: parse_uuid_v4(&area_contest.contest.tenant_id)?,
                election_event_id: parse_uuid_v4(&area_contest.contest.election_event_id)?,
                census: election_cast_votes_count
                    .map(|data| data.census as u64)
                    .unwrap_or(0),
                total_votes: election_cast_votes_count
                    .map(|data| data.cast_votes as u64)
                    .unwrap_or(0),
                ballot_styles: vec![],
                areas: areas.clone(),
                presentation: election_presentation.clone(),
            },
        };

        velvet_election
            .ballot_styles
            .push(area_contest.ballot_style.clone());

        elections_map.insert(election_id.clone(), velvet_election);
    }

    // deduplicate the ballot styles
    event!(Level::INFO, "elections_map len {}", elections_map.len());
    for (key, value) in &elections_map {
        let mut velvet_election: ElectionConfig = value.clone();
        velvet_election
            .ballot_styles
            .sort_by_key(|ballot_style| ballot_style.id.clone());
        velvet_election
            .ballot_styles
            .dedup_by_key(|ballot_style| ballot_style.id.clone());
    }

    // write the election configs
    event!(
        Level::INFO,
        "writing election configs for n elements {}",
        elections_map.len()
    );
    for (election_id, election) in &elections_map {
        let election_config_path: PathBuf = base_tempdir.join(format!(
            "input/default/configs/election__{election_id}/election-config.json"
        ));
        let mut election_config_file = fs::File::create(election_config_path)?;
        writeln!(
            election_config_file,
            "{}",
            serde_json::to_string(&election)?
        )?;
    }
    event!(Level::INFO, "Finished writing election configs");

    Ok(())
}

#[instrument(skip_all, err)]
pub async fn create_election_configs(
    base_tempdir: PathBuf,
    area_contests: &Vec<AreaContestDataType>,
    cast_votes_count: &Vec<ElectionCastVotes>,
    basic_areas: &Vec<TreeNodeArea>,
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
        .iter()
        .map(|election| (election.id.clone(), election.clone()))
        .collect();
    let area_contests_r = area_contests.clone();
    let cast_votes_count_r = cast_votes_count.clone();

    let areas_clone = basic_areas.clone();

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
        &elections
            .iter()
            .map(|election| election.id.clone())
            .collect::<Vec<_>>(),
    )
    .await?;

    let event = election_event.clone();

    // Spawn the task
    let handle = tokio::task::spawn_blocking(move || {
        create_election_configs_blocking(
            base_tempdir.clone(),
            &area_contests_r,
            &cast_votes_count_r,
            &scheduled_events,
            elections_single_map.clone(),
            authoritative_closes.clone(),
            areas_clone.clone(),
            default_language.clone(),
            event.clone(),
        )
    });

    // Await the result
    handle.await?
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
pub async fn call_velvet(base_tally_path: PathBuf, pipe_id: &str) -> Result<State> {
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

        // Move the state into a block for mutable borrow
        let handle = tokio::task::spawn_blocking({
            let mut state = state_opt
                .take()
                .ok_or_else(|| anyhow!("Failed to take state for execution"))?;

            move || {
                let result = state.exec_next();
                (state, result)
            }
        });

        // Await the result and handle JoinError explicitly
        let (new_state, result) = handle.await.map_err(|err| anyhow!("{}", err))?;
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

/// The do-tally pipe's config of a tally run. It gives no seed: velvet takes
/// a fresh one from the operating system when the tally runs and records it
/// with the results, so nobody can work out a lot before the tally. It
/// carries the ties the session's previous results settled by lot
/// (`carried_ties`): a tie that appears again unchanged keeps the
/// candidates drawn then, any other is drawn from the fresh seed.
pub fn do_tally_pipe_config(carried_ties: Vec<LotTie>) -> PipeConfigDoTally {
    PipeConfigDoTally {
        lot_seed: None,
        carried_ties,
    }
}

/// The lots of the tally run in `base_tally_path`: velvet's `lot.json` (its
/// seed, the ties it carried and every tie it settled by lot), which the
/// results event the run produces records. None when do-tally wrote none.
pub fn read_tally_lot(base_tally_path: &Path) -> Result<Option<serde_json::Value>> {
    let path = base_tally_path
        .join("output")
        .join(PipeNameOutputDir::DoTally.as_ref())
        .join(OUTPUT_LOT_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .with_context(|| format!("Error reading the tally's lots {}", path.display()))?;
    Ok(Some(serde_json::from_str(&text).with_context(|| {
        format!("Unreadable tally lots {}", path.display())
    })?))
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
    carried_ties: Vec<LotTie>,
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

    let do_tally_pipe_config = do_tally_pipe_config(carried_ties);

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
                        config: Some(serde_json::to_value(do_tally_pipe_config)?),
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
                None => get_event_areas(hasura_transaction, tenant_id, election_event_id)
                    .await
                    .context("Failed to get event areas")?,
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
    base_tally_path: PathBuf,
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
    carried_ties: Vec<LotTie>,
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

    let basic_areas: Vec<TreeNodeArea> = areas.into_iter().map(|area| area.into()).collect();
    // map<(area_id,contest_id), tally_sheet>
    let tally_sheet_map = create_tally_sheets_map(tally_sheets);
    for area_contest in area_contests {
        prepare_tally_for_area_contest(
            base_tally_path.clone(),
            area_contest,
            &tally_sheet_map,
            tally_session,
            tie_resolutions.get(&area_contest.contest.id),
        )?;
    }
    create_election_configs(
        base_tally_path.clone(),
        area_contests,
        cast_votes_count,
        &basic_areas,
        election_event,
    )
    .await?;

    let database_document_id = populate_sqlite_election_event_data(
        base_tally_path.as_path(),
        hasura_transaction,
        tally_session,
    )
    .await?;

    let elections = export_elections(
        hasura_transaction,
        &election_event.tenant_id,
        &election_event.id,
    )
    .await?;
    create_config_file(
        base_tally_path.clone(),
        report_content_template,
        report_system_template,
        pdf_options,
        tally_session,
        tally_type,
        stamp.as_ref(),
        copies,
        report_time_zones(election_event, &elections, &*load_i18n_defaults().await),
        report_title,
        carried_ties,
    )
    .await?;
    call_velvet(base_tally_path.clone(), "decode-ballots").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot_codec::vec::encode_vec_to_array;
    use velvet::pipes::pipe_inputs::MALFORMED_PLAINTEXT_LINE;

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
}
