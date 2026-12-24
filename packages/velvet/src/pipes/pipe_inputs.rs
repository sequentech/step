// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::error::{Error, Result};
use super::shared_ballot_styles::SharedBallotStyles;
use crate::{
    cli::{state::Stage, CliRun},
    utils::parse_file,
};
use rayon::prelude::*;
use sequent_core::{
    ballot::{Contest, ElectionPresentation, ReportDates, StringifiedPeriodDates},
    services::area_tree::TreeNodeArea,
    types::participation::VotesByChannel,
    util::path::get_folder_name,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
use tracing::{info, instrument};
use uuid::Uuid;

pub const PREFIX_ELECTION: &str = "election__";
pub const PREFIX_CONTEST: &str = "contest__";
pub const PREFIX_AREA: &str = "area__";
pub const PREFIX_TALLY_SHEET: &str = "tally_sheet__";
pub const PREFIX_ALL_AREAS: &str = "all_areas";

pub const DEFAULT_DIR_CONFIGS: &str = "default/configs";
pub const DEFAULT_DIR_BALLOTS: &str = "default/ballots";
pub const DEFAULT_DIR_TALLY_SHEETS: &str = "default/tally_sheets";
pub const DEFAULT_DIR_DATABASE: &str = "default/database";

/// Written to a ballots file in place of a plaintext that does not decode
/// into a number, so that the ballot is still counted.
pub const MALFORMED_PLAINTEXT_LINE: &str = "malformed";

pub const ELECTION_CONFIG_FILE: &str = "election-config.json";
pub const CONTEST_CONFIG_FILE: &str = "contest-config.json";
pub const AREA_CONFIG_FILE: &str = "area-config.json";
pub const BALLOTS_FILE: &str = "ballots.csv";
/// Placed between a ballots file's stem and extension to name the multiplier
/// of the batch it holds: every ballot in `ballots__x4.csv` counts four times.
pub const BATCH_MULTIPLIER_INFIX: &str = "__x";
const UUID_LEN: usize = 36;

/// The file holding the ballots of an area that each count `multiplier` times.
///
/// A ballot counts once unless the area's ballots were split into weight
/// batches, so multiplier 1 is the file every pipe has always used, and only
/// the other batches get a name of their own, e.g. `ballots__x4.csv`.
pub fn batch_file_name(file_name: &str, multiplier: u64) -> String {
    if multiplier == 1 {
        return file_name.to_string();
    }
    match file_name.rsplit_once('.') {
        Some((stem, extension)) => {
            format!("{stem}{BATCH_MULTIPLIER_INFIX}{multiplier}.{extension}")
        }
        None => format!("{file_name}{BATCH_MULTIPLIER_INFIX}{multiplier}"),
    }
}

/// The multiplier of the batch `candidate` holds, if it is `file_name` or one
/// of its batch files. A name shaped like a batch file whose multiplier is not
/// written the way `batch_file_name` writes it is an error rather than another
/// file, so that no ballots are silently left out of a count.
pub fn parse_batch_file_name(file_name: &str, candidate: &str) -> Result<Option<u64>> {
    if candidate == file_name {
        return Ok(Some(1));
    }
    let (stem, extension) = match file_name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (file_name, String::new()),
    };
    let Some(multiplier) = candidate
        .strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix(BATCH_MULTIPLIER_INFIX))
        .and_then(|rest| rest.strip_suffix(extension.as_str()))
    else {
        return Ok(None);
    };
    match multiplier.parse::<u64>() {
        Ok(value) if value > 1 && value.to_string() == multiplier => Ok(Some(value)),
        _ => Err(Error::UnexpectedError(format!(
            "Invalid batch multiplier {multiplier:?} in ballots file {candidate:?}"
        ))),
    }
}

/// Every batch file of `file_name` in `dir`, the plain one included, with the
/// multiplier of each, ordered by multiplier. A missing directory has none, and
/// a symbolic link among several batch files is an error.
pub fn list_batch_files(dir: &Path, file_name: &str) -> Result<Vec<(PathBuf, u64)>> {
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let mut files = vec![];
    for entry in fs::read_dir(dir).map_err(|e| Error::FileAccess(dir.to_path_buf(), e))? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(multiplier) = parse_batch_file_name(file_name, name)? {
            files.push((path, multiplier));
        }
    }
    // Batches are written as files of their own. A link among several could
    // name another batch's file and have its ballots counted at both
    // multipliers.
    if files.len() > 1 {
        if let Some((path, _)) = files.iter().find(|(path, _)| path.is_symlink()) {
            return Err(Error::UnexpectedError(format!(
                "{} is a symbolic link. The ballots files of an area split into vote weight \
                 batches must be regular files",
                path.display()
            )));
        }
    }
    files.sort_by_key(|(_, multiplier)| *multiplier);
    Ok(files)
}

/// Removes `file_name` and its batch files from `dir`. A pipe calls it before
/// writing an area's batches, so that a batch an earlier run wrote into the
/// same output directory, and the current input no longer has, is not left
/// for the next pipe to count.
pub fn remove_batch_files(dir: &Path, file_name: &str) -> Result<()> {
    for (path, _) in list_batch_files(dir, file_name)? {
        fs::remove_file(&path).map_err(|e| Error::FileAccess(path.clone(), e))?;
    }
    Ok(())
}

/// Refuses ballot-by-ballot `output`, such as "Ballot images", for an area
/// whose ballots were split into weight batches. A ballot there stands for
/// several, so showing it once would misstate what was counted, and showing it
/// once per batch would spell out its voter's weight.
pub fn ensure_unbatched(dir: &Path, file_name: &str, output: &str) -> Result<()> {
    match list_batch_files(dir, file_name)?
        .into_iter()
        .find(|(_, multiplier)| *multiplier != 1)
    {
        Some((path, multiplier)) => Err(Error::UnexpectedError(format!(
            "{} holds ballots that each count {multiplier} times. {output} are not \
             available for ballots split into vote weight batches",
            path.display()
        ))),
        None => Ok(()),
    }
}

/// How [`write_json`] lays out a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonLayout {
    Compact,
    Pretty,
}

/// Writes `value` as JSON to `file` through a buffer. Written straight to a
/// file, serde_json makes a system call for every token, which dominates the
/// time of a pipe that writes a file per area-contest.
pub fn write_json<T: Serialize + ?Sized>(
    file: fs::File,
    value: &T,
    layout: JsonLayout,
) -> Result<()> {
    let mut writer = BufWriter::new(file);
    match layout {
        JsonLayout::Compact => serde_json::to_writer(&mut writer, value)?,
        JsonLayout::Pretty => serde_json::to_writer_pretty(&mut writer, value)?,
    }
    writer.flush()?;
    Ok(())
}

#[derive(Debug)]
pub struct PipeInputs {
    pub cli: CliRun,
    pub root_path_config: PathBuf,
    pub root_path_ballots: PathBuf,
    pub root_path_tally_sheets: PathBuf,
    pub root_path_database: PathBuf,
    pub stage: Stage,
    pub election_list: Vec<InputElectionConfig>,
}

impl PipeInputs {
    #[instrument(err, skip_all, name = "PipeInputs::new")]
    pub fn new(cli: CliRun, stage: Stage) -> Result<Self> {
        let root_path_config = &cli.input_dir.join(DEFAULT_DIR_CONFIGS);
        let root_path_ballots = &cli.input_dir.join(DEFAULT_DIR_BALLOTS);
        let root_path_tally_sheets = &cli.input_dir.join(DEFAULT_DIR_TALLY_SHEETS);
        let root_path_database = &cli.input_dir.join(DEFAULT_DIR_DATABASE);

        let election_list = Self::read_input_dir_config(root_path_config.as_path())?;
        Ok(Self {
            cli,
            root_path_config: root_path_config.to_path_buf(),
            root_path_ballots: root_path_ballots.to_path_buf(),
            root_path_tally_sheets: root_path_tally_sheets.to_path_buf(),
            root_path_database: root_path_database.to_path_buf(),
            stage,
            election_list,
        })
    }

    #[instrument(skip_all)]
    pub fn build_path(
        root: &Path,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: Option<&Uuid>,
    ) -> PathBuf {
        let mut path = PathBuf::new();

        path.push(root);
        path.push(format!("{}{}", PREFIX_ELECTION, election_id));

        if let Some(contest_id) = contest_id {
            path.push(format!("{}{}", PREFIX_CONTEST, contest_id));

            if let Some(area_id) = area_id {
                path.push(format!("{}{}", PREFIX_AREA, area_id));
            }
        }

        path
    }

    #[instrument(skip_all)]
    pub fn build_consolidated_report_path(root: &Path, election_id: &Uuid) -> PathBuf {
        let mut path = PathBuf::new();

        path.push(root);
        path.push(format!("{}{}", PREFIX_ELECTION, election_id));
        path.push(format!("{}", PREFIX_ALL_AREAS));

        path
    }

    #[instrument(skip_all)]
    pub fn build_path_by_area(
        root: &Path,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: Option<&Uuid>,
    ) -> PathBuf {
        let mut path = PathBuf::new();

        path.push(root);
        path.push(format!("{}{}", PREFIX_ELECTION, election_id));

        if let Some(area_id) = area_id {
            path.push(format!("{}{}", PREFIX_AREA, area_id));
        }

        if let Some(contest_id) = contest_id {
            path.push(format!("{}{}", PREFIX_CONTEST, contest_id));
        }

        path
    }

    /// Returns the path at which multi contest ballots are present,
    /// relative to some supplied root path.
    ///
    /// This path is used both to find input ballots and to output decoded
    /// ballots.
    ///
    #[instrument(skip_all)]
    pub fn mcballots_path(root: &Path, election_id: &Uuid, area_id: &Uuid) -> PathBuf {
        let mut path = PathBuf::new();

        path.push(root);
        path.push(format!("{}{}", PREFIX_ELECTION, election_id));
        path.push(format!("{}{}", PREFIX_AREA, area_id));

        path
    }

    #[instrument(skip_all)]
    pub fn build_tally_sheet_path(root: &Path, tally_sheet_id: &str) -> PathBuf {
        let mut path = PathBuf::new();

        path.push(root);
        path.push(format!("{}{}", PREFIX_TALLY_SHEET, tally_sheet_id));
        path
    }

    #[instrument(skip_all)]
    pub fn get_tally_sheet_id_from_path(path: &Path) -> Option<String> {
        let Some(folder_name) = get_folder_name(path) else {
            return None;
        };
        if folder_name.starts_with(PREFIX_TALLY_SHEET) {
            folder_name
                .strip_prefix(PREFIX_TALLY_SHEET)
                .map(|val| val.to_string())
        } else {
            None
        }
    }

    #[instrument(err)]
    fn read_input_dir_config(input_dir: &Path) -> Result<Vec<InputElectionConfig>> {
        let entries = fs::read_dir(input_dir)?;

        let mut configs = vec![];
        for entry in entries {
            let config = Self::read_election_list_config(&entry?.path())?;
            configs.push(config);
        }
        // A disk lists the folders in an order of its own, and the serial
        // numbers of the ballots follow this one.
        configs.sort_by_key(|config| config.id);

        Ok(configs)
    }

    #[instrument(err)]
    fn read_election_list_config(path: &Path) -> Result<InputElectionConfig> {
        let entries = fs::read_dir(path)?;

        let election_id =
            Self::parse_path_components(path, PREFIX_ELECTION).ok_or(Error::IDNotFound)?;
        let config_path = path.join(ELECTION_CONFIG_FILE);
        if !config_path.exists() {
            return Err(Error::ElectionConfigNotFound(election_id));
        }
        let config_file =
            fs::File::open(&config_path).map_err(|e| Error::FileAccess(config_path.clone(), e))?;

        let election: ElectionConfig = parse_file(config_file)?;

        // Each contest folder holds a config file per area, so they are
        // read in parallel.
        let contest_paths = Self::list_dirs(entries)?;
        let configs = contest_paths
            .par_iter()
            .map(|path| Self::read_contest_list_config(path, election_id))
            .collect::<Result<Vec<InputContestConfig>>>()?;

        Ok(InputElectionConfig {
            id: election_id,
            name: election.name,
            alias: election.alias,
            description: election.description,
            annotations: election.annotations,
            election_event_annotations: election.election_event_annotations,
            dates: election.dates,
            ballot_styles: election.ballot_styles,
            contest_list: configs,
            path: path.to_path_buf(),
            census: election.census,
            total_votes: election.total_votes,
            areas: election.areas,
            presentation: election.presentation,
        })
    }

    #[instrument(err)]
    fn read_contest_list_config(path: &Path, election_id: Uuid) -> Result<InputContestConfig> {
        let contest_id =
            Self::parse_path_components(path, PREFIX_CONTEST).ok_or(Error::IDNotFound)?;
        let config_path_contest = path.join(CONTEST_CONFIG_FILE);
        if !config_path_contest.exists() {
            return Err(Error::ContestConfigNotFound(contest_id));
        }
        let config_file = fs::File::open(&config_path_contest)
            .map_err(|e| Error::FileAccess(config_path_contest.clone(), e))?;
        let contest: Contest = parse_file(config_file)?;

        let area_paths = Self::list_dirs(fs::read_dir(path)?)?;
        let configs = area_paths
            .into_par_iter()
            .map(|path_area| -> Result<InputAreaConfig> {
                let area_id = Self::parse_path_components(&path_area, PREFIX_AREA)
                    .ok_or(Error::IDNotFound)?;

                let config_path_area = path
                    .join(format!("{PREFIX_AREA}{area_id}"))
                    .join(AREA_CONFIG_FILE);

                if !config_path_area.exists() {
                    return Err(Error::AreaConfigNotFound(area_id));
                }

                let config_file = fs::File::open(&config_path_area)
                    .map_err(|e| Error::FileAccess(config_path_area.clone(), e))?;
                let area_config: AreaConfig = parse_file(config_file)?;

                Ok(InputAreaConfig {
                    id: area_id,
                    election_id,
                    contest_id,
                    census: area_config.census,
                    auditable_votes: area_config.auditable_votes,
                    path: path_area,
                    area: area_config,
                })
            })
            .collect::<Result<Vec<InputAreaConfig>>>()?;

        Ok(InputContestConfig {
            id: contest_id,
            election_id,
            contest,
            area_list: configs,
            path: path.to_path_buf(),
        })
    }

    /// The folders among `entries`, by name: a disk lists them in an order of
    /// its own.
    fn list_dirs(entries: fs::ReadDir) -> Result<Vec<PathBuf>> {
        let mut dirs = vec![];
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            }
        }
        dirs.sort();
        Ok(dirs)
    }

    #[instrument]
    fn parse_path_components(path: &Path, prefix: &str) -> Option<Uuid> {
        for component in path.components() {
            let part = component.as_os_str().to_string_lossy();

            if let Some(res) = part.strip_prefix(prefix) {
                let slice = &res[res.len() - UUID_LEN..];
                // Check if the string length is at least 36
                if res.len() >= UUID_LEN {
                    // Use the last 36 characters for UUID parsing
                    return Uuid::parse_str(slice).ok();
                }
            }
        }

        None
    }
}

#[derive(Debug)]
pub struct InputElectionConfig {
    pub id: Uuid,
    pub name: String,
    pub alias: String,
    pub description: String,
    pub dates: Option<StringifiedPeriodDates>,
    pub annotations: HashMap<String, String>,
    pub election_event_annotations: HashMap<String, String>,
    pub ballot_styles: SharedBallotStyles,
    pub contest_list: Vec<InputContestConfig>,
    pub path: PathBuf,
    pub census: u64,
    pub total_votes: u64,
    pub areas: Vec<TreeNodeArea>,
    pub presentation: Option<ElectionPresentation>,
}

/// The contests of one area. They are borrowed from the election's contest
/// list, which holds each contest once, rather than copied for every area
/// they run in.
#[derive(Debug, Clone)]
pub struct AreaContest<'a> {
    pub area_name: String,
    pub contests: Vec<&'a Contest>,
}

impl InputElectionConfig {
    #[instrument(skip_all)]
    pub(crate) fn get_area_contest_map(&self) -> HashMap<Uuid, AreaContest<'_>> {
        let mut ret: HashMap<Uuid, AreaContest<'_>> = HashMap::new();

        for contest_input in &self.contest_list {
            for area_input in &contest_input.area_list {
                let key = area_input.id;
                let value = &contest_input.contest;
                let area_name = area_input.area.name.clone();
                if let Some(area_contests) = ret.get_mut(&key) {
                    area_contests.contests.push(value);
                } else {
                    ret.insert(
                        key,
                        AreaContest {
                            area_name,
                            contests: vec![value],
                        },
                    );
                }
            }
        }

        ret
    }
}

#[derive(Debug)]
pub struct InputContestConfig {
    pub id: Uuid,
    pub election_id: Uuid,
    pub contest: Contest,
    pub area_list: Vec<InputAreaConfig>,
    pub path: PathBuf,
}

#[derive(Debug)]
pub struct InputAreaConfig {
    pub id: Uuid,
    pub election_id: Uuid,
    pub contest_id: Uuid,
    pub census: u64,
    pub auditable_votes: u64,
    pub path: PathBuf,
    pub area: AreaConfig,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ElectionConfig {
    pub id: Uuid,
    pub name: String,
    pub alias: String,
    pub description: String,
    pub annotations: HashMap<String, String>,
    pub election_event_annotations: HashMap<String, String>,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub census: u64,
    pub total_votes: u64,
    pub ballot_styles: SharedBallotStyles,
    pub areas: Vec<TreeNodeArea>,
    pub dates: Option<StringifiedPeriodDates>,
    pub presentation: Option<ElectionPresentation>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AreaConfig {
    pub id: Uuid,
    pub name: String,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub census: u64,
    pub parent_id: Option<Uuid>,
    pub auditable_votes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub votes_by_channel: Option<VotesByChannel>,
}

impl Into<TreeNodeArea> for &AreaConfig {
    fn into(self) -> TreeNodeArea {
        TreeNodeArea {
            id: self.id.to_string(),
            tenant_id: self.tenant_id.to_string(),
            annotations: Default::default(),
            election_event_id: self.election_event_id.to_string(),
            parent_id: self.parent_id.clone().map(|val| val.to_string()),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixtures::elections::get_election_config_2;
    use sequent_core::ballot::BallotStyle;
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    fn area_input(
        area_id: Uuid,
        election_id: Uuid,
        contest_id: Uuid,
        name: &str,
    ) -> InputAreaConfig {
        InputAreaConfig {
            id: area_id,
            election_id,
            contest_id,
            census: 0,
            auditable_votes: 0,
            path: PathBuf::new(),
            area: AreaConfig {
                id: area_id,
                name: name.to_string(),
                tenant_id: Uuid::nil(),
                election_event_id: Uuid::nil(),
                election_id,
                census: 0,
                parent_id: None,
                auditable_votes: 0,
                votes_by_channel: None,
            },
        }
    }

    /// Each area lists the contests that run in it, in contest list order,
    /// as the election's own contests rather than copies of them.
    #[test]
    fn the_area_contest_map_borrows_the_election_contests() {
        let election_id = Uuid::new_v4();
        let areas: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
        let contest_list: Vec<InputContestConfig> = (0..3)
            .map(|index| {
                let contest_id = Uuid::new_v4();
                InputContestConfig {
                    id: contest_id,
                    election_id,
                    contest: Contest {
                        id: contest_id.to_string(),
                        election_id: election_id.to_string(),
                        name: Some(format!("Contest {index}")),
                        ..Default::default()
                    },
                    // contest 0 in every area, contest 1 in the first two,
                    // contest 2 in the last
                    area_list: areas
                        .iter()
                        .enumerate()
                        .filter(|(area_index, _)| match index {
                            0 => true,
                            1 => *area_index < 2,
                            _ => *area_index == 2,
                        })
                        .map(|(area_index, area_id)| {
                            area_input(
                                *area_id,
                                election_id,
                                contest_id,
                                &format!("Area {area_index}"),
                            )
                        })
                        .collect(),
                    path: PathBuf::new(),
                }
            })
            .collect();
        let election = InputElectionConfig {
            id: election_id,
            name: String::new(),
            alias: String::new(),
            description: String::new(),
            dates: None,
            annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            ballot_styles: Default::default(),
            contest_list,
            path: PathBuf::new(),
            census: 0,
            total_votes: 0,
            areas: vec![],
            presentation: None,
        };

        let map = election.get_area_contest_map();

        assert_eq!(map.len(), 3);
        let contests = &election.contest_list;
        for (area_index, expected) in [vec![0, 1], vec![0, 1], vec![0, 2]].iter().enumerate() {
            let area_contests = &map[&areas[area_index]];
            assert_eq!(area_contests.area_name, format!("Area {area_index}"));
            assert_eq!(area_contests.contests.len(), expected.len());
            for (contest, index) in area_contests.contests.iter().zip(expected) {
                assert!(std::ptr::eq(*contest, &contests[*index].contest));
            }
        }
    }

    /// A disk lists folders in an order of its own. Ballot serial numbers
    /// follow the elections, so theirs has to be the same on every machine.
    #[test]
    fn elections_contests_and_areas_are_read_in_id_order() -> Result<()> {
        fn write_config<T: Serialize>(dir: &Path, file_name: &str, config: &T) -> Result<()> {
            fs::create_dir_all(dir)?;
            fs::write(dir.join(file_name), serde_json::to_vec(config)?)?;
            Ok(())
        }

        let input_dir = tempdir()?;
        let mut folders = BTreeSet::new();
        for _ in 0..8 {
            let election = ElectionConfig {
                id: Uuid::new_v4(),
                ..get_election_config_2()
            };
            let election_dir = input_dir
                .path()
                .join(format!("{PREFIX_ELECTION}{}", election.id));
            write_config(&election_dir, ELECTION_CONFIG_FILE, &election)?;
            for _ in 0..8 {
                let contest_id = Uuid::new_v4();
                let contest_dir = election_dir.join(format!("{PREFIX_CONTEST}{contest_id}"));
                write_config(&contest_dir, CONTEST_CONFIG_FILE, &Contest::default())?;
                for _ in 0..8 {
                    let area = area_input(Uuid::new_v4(), election.id, contest_id, "Area");
                    let area_dir = contest_dir.join(format!("{PREFIX_AREA}{}", area.id));
                    write_config(&area_dir, AREA_CONFIG_FILE, &area.area)?;
                    folders.insert((election.id, contest_id, area.id));
                }
            }
        }

        let elections = PipeInputs::read_input_dir_config(input_dir.path())?;

        let read: Vec<(Uuid, Uuid, Uuid)> = elections
            .iter()
            .flat_map(|election| &election.contest_list)
            .flat_map(|contest| &contest.area_list)
            .map(|area| (area.election_id, area.contest_id, area.id))
            .collect();
        assert_eq!(read, folders.into_iter().collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn a_batch_counted_once_keeps_the_plain_file_name() {
        assert_eq!(batch_file_name(BALLOTS_FILE, 1), BALLOTS_FILE);
        assert_eq!(batch_file_name(BALLOTS_FILE, 4), "ballots__x4.csv");
        assert_eq!(
            batch_file_name("decoded_ballots.json", 2_147_483_648),
            "decoded_ballots__x2147483648.json"
        );
        assert_eq!(batch_file_name("ballots", 2), "ballots__x2");
    }

    #[test]
    fn batch_file_names_parse_back_to_their_multiplier() {
        for multiplier in [1u64, 2, 4, 65_536, 2_147_483_648, u64::MAX] {
            let name = batch_file_name(BALLOTS_FILE, multiplier);
            assert_eq!(
                parse_batch_file_name(BALLOTS_FILE, &name).unwrap(),
                Some(multiplier),
                "{name}"
            );
        }
    }

    #[test]
    fn unrelated_files_are_not_batches() {
        for name in [
            "area-config.json",
            "ballots.csv.bak",
            "decoded_ballots.json",
            "ballots_x4.csv",
            "ballots__x4.json",
        ] {
            assert_eq!(
                parse_batch_file_name(BALLOTS_FILE, name).unwrap(),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn a_malformed_multiplier_is_an_error_not_a_skipped_file() {
        // Skipping it would leave its ballots out of the count.
        for name in [
            "ballots__x.csv",
            "ballots__x1.csv",
            "ballots__x0.csv",
            "ballots__x04.csv",
            "ballots__x+4.csv",
            "ballots__x4a.csv",
            "ballots__x18446744073709551616.csv",
        ] {
            assert!(
                parse_batch_file_name(BALLOTS_FILE, name).is_err(),
                "{name} should be refused"
            );
        }
    }

    #[test]
    fn ballot_by_ballot_output_is_refused_only_for_multiplied_batches() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(BALLOTS_FILE), "").unwrap();
        assert!(ensure_unbatched(dir.path(), BALLOTS_FILE, "Ballot images").is_ok());
        assert!(
            ensure_unbatched(&dir.path().join("missing"), BALLOTS_FILE, "Ballot images").is_ok()
        );

        fs::write(dir.path().join("ballots__x2.csv"), "").unwrap();
        assert!(ensure_unbatched(dir.path(), BALLOTS_FILE, "Ballot images").is_err());
    }

    #[test]
    fn removing_batch_files_keeps_every_other_file() {
        let dir = tempdir().unwrap();
        for name in [
            BALLOTS_FILE,
            "ballots__x2.csv",
            "ballots__x8.csv",
            "area-config.json",
        ] {
            fs::write(dir.path().join(name), "").unwrap();
        }

        remove_batch_files(dir.path(), BALLOTS_FILE).unwrap();

        assert!(list_batch_files(dir.path(), BALLOTS_FILE)
            .unwrap()
            .is_empty());
        assert!(dir.path().join("area-config.json").is_file());
        assert!(remove_batch_files(&dir.path().join("missing"), BALLOTS_FILE).is_ok());
    }

    /// A link could name another batch's file and have its ballots counted at
    /// two multipliers. A lone ballots file may still be a link.
    #[cfg(unix)]
    #[test]
    fn a_linked_batch_file_is_refused_only_beside_other_batches() {
        let batched = tempdir().unwrap();
        fs::write(batched.path().join(BALLOTS_FILE), "").unwrap();
        std::os::unix::fs::symlink(
            batched.path().join(BALLOTS_FILE),
            batched.path().join("ballots__x2.csv"),
        )
        .unwrap();
        assert!(list_batch_files(batched.path(), BALLOTS_FILE).is_err());

        let single = tempdir().unwrap();
        fs::write(single.path().join("source.csv"), "").unwrap();
        std::os::unix::fs::symlink(
            single.path().join("source.csv"),
            single.path().join(BALLOTS_FILE),
        )
        .unwrap();
        assert_eq!(
            list_batch_files(single.path(), BALLOTS_FILE).unwrap(),
            vec![(single.path().join(BALLOTS_FILE), 1)]
        );
    }

    #[test]
    fn batch_files_are_listed_with_their_multipliers_in_order() {
        let dir = tempdir().unwrap();
        for name in [
            "ballots__x8.csv",
            BALLOTS_FILE,
            "ballots__x2.csv",
            "area-config.json",
        ] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        fs::create_dir(dir.path().join("ballots__x16.csv")).unwrap();

        let files = list_batch_files(dir.path(), BALLOTS_FILE).unwrap();

        assert_eq!(
            files,
            vec![
                (dir.path().join(BALLOTS_FILE), 1),
                (dir.path().join("ballots__x2.csv"), 2),
                (dir.path().join("ballots__x8.csv"), 8),
            ]
        );
        assert_eq!(
            list_batch_files(&dir.path().join("missing"), BALLOTS_FILE).unwrap(),
            vec![]
        );
    }

    /// Ballot styles for `areas` areas of one election, each voting on
    /// `contests_per_area` of `contests` contests, with presentation and
    /// candidate data of a realistic size. Everything but the area and the
    /// choice of contests is the same in every style, as publication writes it.
    pub(crate) fn realistic_ballot_styles(
        areas: usize,
        contests: usize,
        contests_per_area: usize,
    ) -> Vec<BallotStyle> {
        use sequent_core::ballot::{AreaAnnotations, Candidate, PublicKeyConfig};
        let (tenant_id, event_id, election_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let text = |label: &str, len: usize| format!("{label} {}", "x".repeat(len));
        let all_contests: Vec<Contest> = (0..contests)
            .map(|index| {
                let contest_id = Uuid::new_v4().to_string();
                Contest {
                    id: contest_id.clone(),
                    tenant_id: tenant_id.to_string(),
                    election_event_id: event_id.to_string(),
                    election_id: election_id.to_string(),
                    name: Some(format!("Contest {index}")),
                    description: Some(text("description", 400)),
                    max_votes: 1,
                    min_votes: 0,
                    winning_candidates_num: 1,
                    annotations: Some(HashMap::from([
                        ("a".to_string(), text("annotation a", 100)),
                        ("b".to_string(), text("annotation b", 100)),
                    ])),
                    candidates: (0..20)
                        .map(|candidate| Candidate {
                            id: Uuid::new_v4().to_string(),
                            tenant_id: tenant_id.to_string(),
                            election_event_id: event_id.to_string(),
                            election_id: election_id.to_string(),
                            contest_id: contest_id.clone(),
                            name: Some(format!("Candidate {candidate}")),
                            description: Some(text("candidate", 150)),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }
            })
            .collect();
        let event_annotations = HashMap::from([
            ("event a".to_string(), text("event", 6_000)),
            ("event b".to_string(), text("event", 2_000)),
        ]);
        let election_annotations = HashMap::from([
            ("election a".to_string(), text("election", 1_500)),
            ("election b".to_string(), text("election", 500)),
        ]);
        (0..areas)
            .map(|area| BallotStyle {
                id: Uuid::new_v4().to_string(),
                tenant_id: tenant_id.to_string(),
                election_event_id: event_id.to_string(),
                election_id: election_id.to_string(),
                num_allowed_revotes: Some(1),
                description: Some(text("election description", 300)),
                public_key: Some(PublicKeyConfig {
                    public_key: "ajR/I9RqyOwbpsVRucSNOgXVLCvLpfQxCgPoXGQ2RF4".into(),
                    is_demo: false,
                }),
                area_id: Uuid::new_v4().to_string(),
                area_presentation: None,
                // a copy per area, equal to every other copy
                contests: (0..contests_per_area)
                    .map(|offset| all_contests[(area + offset * 7) % contests].clone())
                    .collect(),
                election_event_presentation: None,
                election_presentation: Some(ElectionPresentation::default()),
                election_dates: None,
                election_event_annotations: Some(event_annotations.clone()),
                election_annotations: Some(election_annotations.clone()),
                area_annotations: (area % 3 == 0).then(|| {
                    serde_json::from_value::<AreaAnnotations>(serde_json::json!({ "weight": 2 }))
                        .unwrap()
                }),
                multi_contest_encoding_mode: None,
            })
            .collect()
    }

    fn election_config_with(ballot_styles: Vec<BallotStyle>) -> ElectionConfig {
        ElectionConfig {
            id: Uuid::new_v4(),
            name: "Election".to_string(),
            alias: String::new(),
            description: String::new(),
            annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            tenant_id: Uuid::new_v4(),
            election_event_id: Uuid::new_v4(),
            census: 0,
            total_votes: 0,
            ballot_styles: ballot_styles.into(),
            areas: vec![],
            dates: None,
            presentation: None,
        }
    }

    /// The election config holds what every ballot style shares once, each
    /// distinct contest once, and per area only what is the area's own: its
    /// size grows with the areas by a small amount each, not by a whole
    /// ballot style.
    #[test]
    fn the_election_config_stores_shared_ballot_style_data_once() {
        let (areas, contests, per_area) = (1_000, 50, 5);
        let styles = realistic_ballot_styles(areas, contests, per_area);
        let one_style = serde_json::to_vec(&styles[0]).unwrap().len();
        let mut distinct = HashMap::new();
        for style in &styles {
            for contest in &style.contests {
                distinct.insert(
                    contest.id.clone(),
                    serde_json::to_vec(contest).unwrap().len(),
                );
            }
        }
        assert_eq!(distinct.len(), contests);
        let contest_bytes: usize = distinct.values().sum();
        let legacy = serde_json::to_vec(&styles).unwrap().len();

        let bytes = serde_json::to_vec(&election_config_with(styles))
            .unwrap()
            .len();

        eprintln!(
            "election-config.json for {areas} areas x {per_area} of {contests} contests: \
             {legacy} bytes as one ballot style per area, {bytes} bytes now"
        );
        // one ballot style, every contest once, and well under 1 kB per area
        let bound = one_style + contest_bytes + areas * 1_000;
        assert!(bytes < bound, "{bytes} bytes, expected under {bound}");
    }
}
