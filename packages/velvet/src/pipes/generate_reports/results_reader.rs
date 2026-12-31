// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reads the results of a tally a bounded number of reports at a time.
//!
//! [`GenerateReports::read_reports`] returns every contest and area-contest
//! report of every election at once. An election with tens of thousands of
//! areas has hundreds of thousands of area-contests, and each report holds a
//! copy of its contest, so the results tables are written from chunks of
//! [`RESULTS_CHUNK_REPORTS`] reports instead, in the same order.

use rayon::prelude::*;
use sequent_core::ballot::BlankBallotsPolicy;
use sequent_core::ballot::ContestEncryptionPolicy;
use sequent_core::services::area_tree::TreeNodeArea;
use std::collections::HashMap;
use tracing::instrument;

use super::generate_reports::{
    compare_report_contests, compare_text, compute_report, BasicArea, ContestOrder,
    ElectionReportDataComputed, GenerateReports, ReportData, ReportDataComputed,
};
use crate::pipes::error::Result;
use crate::pipes::pipe_inputs::{InputAreaConfig, InputContestConfig, InputElectionConfig};

/// The most reports read and held at once by [`ElectionResults::chunks`].
pub const RESULTS_CHUNK_REPORTS: usize = 512;

/// The results of one election, read in chunks.
pub struct ElectionResults<'a> {
    pipe: &'a GenerateReports,
    election: &'a InputElectionConfig,
    areas: HashMap<&'a str, &'a TreeNodeArea>,
    /// The contests in report order, each with its areas in report order.
    contests: Vec<(&'a InputContestConfig, Vec<&'a InputAreaConfig>)>,
    blank_ballots: Option<u64>,
    chunk_reports: usize,
}

/// One report to read: a contest's, or one of its areas'.
#[derive(Clone, Copy)]
enum ReportUnit<'a> {
    Contest(&'a InputContestConfig),
    Area(&'a InputContestConfig, &'a InputAreaConfig),
}

impl GenerateReports {
    /// The results of every election, to be read in chunks. Nothing but the
    /// result that the blank ballots count comes from is read yet.
    #[instrument(err, skip_all)]
    pub fn election_results(&self) -> Result<Vec<ElectionResults<'_>>> {
        let config = self.get_config()?;
        let multi_contest_encrypt = config
            .tally_session_configuration
            .clone()
            .map(|c| {
                c.contest_encryption_policy
                    .map(|c| c == ContestEncryptionPolicy::MULTIPLE_CONTESTS)
                    .unwrap_or(false)
            })
            .unwrap_or(false);

        self.pipe_inputs
            .election_list
            .iter()
            .map(|election| {
                let is_blank_ballots_enabled = multi_contest_encrypt
                    && election
                        .presentation
                        .clone()
                        .and_then(|p| p.blank_ballots_policy)
                        == Some(BlankBallotsPolicy::ENABLED);
                ElectionResults::new(self, election, is_blank_ballots_enabled)
            })
            .collect()
    }

    /// The report of a contest, or of one of its areas, as read from the
    /// tally and mark-winners outputs.
    pub(super) fn read_report(
        &self,
        election: &InputElectionConfig,
        contest: &InputContestConfig,
        area: Option<&InputAreaConfig>,
    ) -> Result<ReportData> {
        let area_id = area.map(|area| &area.id);
        let contest_result =
            self.read_contest_result(&election.id, Some(&contest.id), area_id, false, None)?;
        let winners = self.read_winners(&election.id, Some(&contest.id), area_id, false, None)?;
        Ok(ReportData {
            election_name: election.name.clone(),
            election_alias: election.alias.clone(),
            election_id: election.id.to_string(),
            election_event_id: contest.contest.election_event_id.clone(),
            tenant_id: contest.contest.tenant_id.clone(),
            election_description: election.description.clone(),
            election_dates: election.dates.clone(),
            election_annotations: election.annotations.clone(),
            election_event_annotations: election.election_event_annotations.clone(),
            contest: Some(contest.contest.clone()),
            contest_result: Some(contest_result),
            area: area.map(|area| BasicArea {
                id: area.id.to_string(),
                name: area.area.name.clone(),
            }),
            winners,
            channel_type: None,
            election_results: None,
        })
    }
}

impl<'a> ElectionResults<'a> {
    fn new(
        pipe: &'a GenerateReports,
        election: &'a InputElectionConfig,
        is_blank_ballots_enabled: bool,
    ) -> Result<Self> {
        let areas = election
            .areas
            .iter()
            .map(|area| (area.id.as_str(), area))
            .collect();

        // The order sort_report_sections gives the reports: by contest, the
        // contest's report first, then its areas by name. Both sorts are
        // stable, as that one is.
        let order = ContestOrder::of_election(election);
        let mut contests: Vec<(&InputContestConfig, Vec<&InputAreaConfig>)> = election
            .contest_list
            .iter()
            .map(|contest| {
                let mut areas: Vec<&InputAreaConfig> = contest.area_list.iter().collect();
                areas.sort_by(|left, right| compare_text(&left.area.name, &right.area.name));
                (contest, areas)
            })
            .collect();
        contests.sort_by(|(left, _), (right, _)| {
            compare_report_contests(
                Some(&left.contest),
                Some(&right.contest),
                &order.contests_order,
                &order.positions,
            )
        });

        // The ballot's blank ballots, from the first contest in the
        // election's contest list that isn't acclaimed (or the first one).
        let blank_ballots = if is_blank_ballots_enabled {
            let contest = election
                .contest_list
                .iter()
                .find(|contest| !contest.contest.is_acclaimed())
                .or_else(|| election.contest_list.first());
            match contest {
                Some(contest) => pipe
                    .read_report(election, contest, None)?
                    .contest_result
                    .as_ref()
                    .and_then(|result| result.extended_metrics.as_ref())
                    .map(|metrics| metrics.total_blank_ballots),
                None => None,
            }
        } else {
            None
        };

        Ok(ElectionResults {
            pipe,
            election,
            areas,
            contests,
            blank_ballots,
            chunk_reports: RESULTS_CHUNK_REPORTS,
        })
    }

    pub fn election(&self) -> &'a InputElectionConfig {
        self.election
    }

    /// The election's totals, without its reports.
    pub fn summary(&self) -> ElectionReportDataComputed {
        ElectionReportDataComputed {
            election_id: self.election.id.to_string(),
            area: None,
            census: self.election.census,
            total_votes: self.election.total_votes,
            blank_ballots: self.blank_ballots,
            reports: vec![],
        }
    }

    /// The contests in report order.
    pub fn contests(&self) -> impl Iterator<Item = &'a InputContestConfig> + use<'_, 'a> {
        self.contests.iter().map(|(contest, _)| *contest)
    }

    /// How many reports the election has: one per contest and one per
    /// area-contest.
    pub fn report_count(&self) -> usize {
        self.contests.iter().map(|(_, areas)| 1 + areas.len()).sum()
    }

    fn units(&self) -> impl Iterator<Item = ReportUnit<'a>> + use<'_, 'a> {
        self.contests.iter().flat_map(|(contest, areas)| {
            std::iter::once(ReportUnit::Contest(contest)).chain(
                areas
                    .iter()
                    .map(move |area| ReportUnit::Area(contest, area)),
            )
        })
    }

    /// The election's reports, in the order [`GenerateReports::read_reports`]
    /// lists them, at most [`RESULTS_CHUNK_REPORTS`] at a time. A chunk's
    /// reports are read in parallel.
    pub fn chunks(&self) -> impl Iterator<Item = Result<Vec<ReportDataComputed>>> + use<'_, 'a> {
        let mut units = self.units().peekable();
        std::iter::from_fn(move || {
            units.peek()?;
            let chunk: Vec<ReportUnit<'a>> = units.by_ref().take(self.chunk_reports).collect();
            Some(self.read_chunk(&chunk))
        })
    }

    fn read_chunk(&self, units: &[ReportUnit<'a>]) -> Result<Vec<ReportDataComputed>> {
        units
            .par_iter()
            .map(|unit| {
                let (contest, area) = match unit {
                    ReportUnit::Contest(contest) => (*contest, None),
                    ReportUnit::Area(contest, area) => (*contest, Some(*area)),
                };
                let report = self.pipe.read_report(self.election, contest, area)?;
                let area_node =
                    area.and_then(|area| self.areas.get(area.id.to_string().as_str()).copied());
                Ok(compute_report(&report, area_node))
            })
            .collect()
    }

    /// The election's first report, the first of its first chunk.
    pub fn first_report(&self) -> Result<Option<ReportDataComputed>> {
        let first: Vec<ReportUnit<'a>> = self.units().take(1).collect();
        Ok(self.read_chunk(&first)?.pop())
    }

    /// Every report of the election at once.
    pub fn read_all(&self) -> Result<ElectionReportDataComputed> {
        let mut election = self.summary();
        election.reports.reserve(self.report_count());
        for chunk in self.chunks() {
            election.reports.extend(chunk?);
        }
        Ok(election)
    }

    #[cfg(test)]
    pub(super) fn with_chunk_reports(mut self, chunk_reports: usize) -> Self {
        self.chunk_reports = chunk_reports.max(1);
        self
    }
}
