// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use rand::seq::SliceRandom;
use rand::thread_rng;
use rayon::prelude::*;
use sequent_core::{
    ballot::{
        BlankBallotsPolicy, Candidate, CandidatesOrder, ConsolidatedReportPolicy, Contest,
        ContestEncryptionPolicy, ContestsOrder, DeclineToVotePolicy, StringifiedPeriodDates,
        TallyReportsPolicy,
    },
    serialization::deserialize_with_path::{deserialize_str, deserialize_value},
    services::{
        area_tree::TreeNodeArea,
        pdf,
        reports::{self, CompiledTemplates, TemplateVariables},
    },
    sqlite::results_election_area,
    types::{
        ceremonies::{CountingAlgType, TallyType},
        participation::ParticipationChannel,
        to_map::ToMap,
    },
    util::{date_time::get_date_and_time, path::list_subfolders},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cmp::{self, Ordering};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};
use tracing::{instrument, warn};
use uuid::Uuid;
use voting_crypto::hash::hash_b64;

use crate::{
    config::generate_reports::{
        CandidatesOrderPolicy, ContestReportConfig, PipeConfigGenerateReports,
        CONTEST_REPORT_CONFIG,
    },
    pipes::{
        do_tally::{
            list_tally_sheet_subfolders, CandidateResult, ContestResult, OUTPUT_BREAKDOWNS_FOLDER,
            OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER, OUTPUT_CONTEST_RESULT_FILE,
        },
        mark_winners::{WinnerResult, OUTPUT_WINNERS},
        pipe_inputs::{
            AreaConfig, InputAreaConfig, InputContestConfig, InputElectionConfig, PipeInputs,
        },
        pipe_name::PipeNameOutputDir,
        report_manifest::write_folder_manifest,
        Pipe,
    },
};
use crate::{
    pipes::error::{Error, Result},
    utils::parse_file,
};

pub const OUTPUT_PDF: &str = "report.pdf";
pub const OUTPUT_HTML: &str = "report.html";
pub const OUTPUT_JSON: &str = "report.json";
pub const OUTPUT_ALL_AREAS_JSON: &str = "all_areas_results.json";
pub const OUTPUT_ALL_AREAS_HTML: &str = "all_areas_results.html";

#[cfg(test)]
#[path = "../../../tests/support/report_boundaries.rs"]
mod boundary_tests;

#[derive(Debug)]
pub struct GenerateReports {
    pub pipe_inputs: PipeInputs,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
}

pub struct GeneratedReportsBytes {
    bytes_pdf: Option<Vec<u8>>,
    bytes_html: Vec<u8>,
    bytes_json: Vec<u8>,
}

/// Adds the run's time variables to a report's template variables
/// (VOTE-LIFECYCLE): the event's (`electionEventTimezone`, timezone texts)
/// and the report's election zone (`electionTimezone`, else the event's).
/// The report's own variables win.
pub fn add_template_time_variables(
    template_vars: &mut serde_json::Map<String, Value>,
    run_variables: &serde_json::Map<String, Value>,
    election_time_zones: &HashMap<String, String>,
    election_id: Option<&str>,
) {
    for (key, value) in run_variables {
        // The run's electionTimezone is the primary fallback; choose the
        // report's target before filling that key.
        if key == reports::ELECTION_TIMEZONE_VAR {
            continue;
        }
        template_vars
            .entry(key.clone())
            .or_insert_with(|| value.clone());
    }
    let election_zone = election_id
        .and_then(|election_id| election_time_zones.get(election_id))
        .map(|zone| Value::String(zone.clone()))
        .or_else(|| {
            run_variables
                .get(reports::ELECTION_EVENT_TIMEZONE_VAR)
                .cloned()
        });
    if let Some(zone) = election_zone {
        template_vars
            .entry(reports::ELECTION_TIMEZONE_VAR.to_string())
            .or_insert(zone);
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TemplateData {
    pub execution_annotations: HashMap<String, String>,
    pub reports: Vec<ReportDataComputed>,
}

/// The fields of [`TemplateData`] as template variables.
pub const EXECUTION_ANNOTATIONS_VAR: &str = "execution_annotations";
const REPORTS_VAR: &str = "reports";
pub const COPY_NUMBER_VAR: &str = "copy_number";
pub const COPY_TOTAL_VAR: &str = "copy_total";

fn template_error(error: impl std::fmt::Display) -> Error {
    Error::UnexpectedError(format!(
        "Error during render_template_text from report.hbs template file: {}",
        error
    ))
}

/// A report's content as it is printed: once, or for a report printed in
/// several copies once for each, one after another, each on its own pages
/// and named in `execution_annotations.copy_number` and `copy_total`, which
/// are left in the variables.
pub fn render_copies(
    templates: &CompiledTemplates,
    template_name: &str,
    variables: &mut TemplateVariables,
    copies: u32,
) -> Result<String> {
    let render = |variables: &TemplateVariables| -> Result<String> {
        let content = templates
            .render_variables(template_name, variables)
            .map_err(template_error)?;
        Ok(format!("{REPORT_BASE_PREFIX}{content}"))
    };
    if copies <= 1 {
        return render(variables);
    }
    let mut annotations = variables
        .get(EXECUTION_ANNOTATIONS_VAR)
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut rendered = String::new();
    for number in 1..=copies {
        if let Value::Object(annotations) = &mut annotations {
            annotations.insert(COPY_NUMBER_VAR.into(), Value::String(number.to_string()));
            annotations.insert(COPY_TOTAL_VAR.into(), Value::String(copies.to_string()));
        }
        variables.insert(EXECUTION_ANNOTATIONS_VAR, annotations.clone());
        let page_break = if number == 1 {
            ""
        } else {
            " style=\"break-before: page; page-break-before: always;\""
        };
        rendered.push_str(&format!(
            "<div class=\"report-copy\"{page_break}>\n{}\n</div>\n",
            render(variables)?
        ));
    }
    Ok(rendered)
}

impl GenerateReports {
    #[instrument(skip_all, name = "GenerateReports::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        let input_dir = pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::MarkWinners.as_ref());
        let output_dir = pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::GenerateReports.as_ref());

        Self {
            pipe_inputs,
            input_dir,
            output_dir,
        }
    }
    #[instrument(skip_all)]
    pub fn get_config(&self) -> Result<PipeConfigGenerateReports> {
        let pipe_config: PipeConfigGenerateReports = self
            .pipe_inputs
            .stage
            .pipe_config(self.pipe_inputs.stage.current_pipe)
            .and_then(|pc| pc.config)
            .map(|value| serde_json::from_value(value))
            .transpose()?
            .unwrap_or_default();
        Ok(pipe_config)
    }

    #[instrument(err, skip_all)]
    pub fn compute_reports(
        &self,
        reports: Vec<ReportData>,
        areas_map: &HashMap<String, TreeNodeArea>,
        is_consolidated: bool,
    ) -> Result<Vec<ReportDataComputed>> {
        self.compute_election_reports(
            &reports,
            &borrow_areas(areas_map),
            is_consolidated,
            &report_elections(&self.pipe_inputs.election_list),
        )
    }

    #[instrument(err, skip_all)]
    fn compute_election_reports(
        &self,
        reports: &[ReportData],
        areas: &AreaNodes<'_>,
        is_consolidated: bool,
        elections: &HashMap<String, ReportElection<'_>>,
    ) -> Result<Vec<ReportDataComputed>> {
        let no_contest_order = ContestOrder::default();
        let contest_order = reports
            .first()
            .and_then(|report| elections.get(&report.election_id))
            .map(|election| &election.contest_order)
            .unwrap_or(&no_contest_order);
        let mut reports = reports
            .iter()
            .map(|report| {
                let area_id = report.area.as_ref().map(|area| area.id.as_str());
                // An event-level report has no election of its own.
                let contests = elections
                    .get(&report.election_id)
                    .map(|election| election.covered_contests(report));
                compute_report(
                    report,
                    area_id.and_then(|area_id| areas.get(area_id).copied()),
                    covered_registered_voters(area_id, contests.as_deref(), areas),
                )
            })
            .collect::<Vec<ReportDataComputed>>();

        sort_report_sections(
            &mut reports,
            &contest_order.contests_order,
            &contest_order.positions,
            is_consolidated,
        );
        Ok(reports)
    }

    /// The pipe config, its templates compiled and every election's contest
    /// order, for rendering many reports.
    #[instrument(err, skip_all)]
    fn report_renderer(&self) -> Result<ReportRenderer<'_>> {
        ReportRenderer::new(self.get_config()?, &self.pipe_inputs.election_list)
    }

    #[instrument(err, skip_all)]
    pub fn generate_report(
        &self,
        reports: Vec<ReportData>,
        enable_pdfs: bool,
        election_hash: Option<String>,
        areas_map: &HashMap<String, TreeNodeArea>,
        is_consolidated: bool,
    ) -> Result<(GeneratedReportsBytes, String)> {
        self.render_report(
            &self.report_renderer()?,
            &reports,
            enable_pdfs,
            election_hash,
            &borrow_areas(areas_map),
            is_consolidated,
        )
    }

    #[instrument(err, skip_all)]
    fn render_report(
        &self,
        renderer: &ReportRenderer<'_>,
        reports: &[ReportData],
        enable_pdfs: bool,
        election_hash: Option<String>,
        areas: &AreaNodes<'_>,
        is_consolidated: bool,
    ) -> Result<(GeneratedReportsBytes, String)> {
        let rendered = self.render_report_text(
            renderer,
            reports,
            enable_pdfs,
            election_hash,
            areas,
            is_consolidated,
        )?;

        let bytes_pdf = match rendered.pdf_html {
            Some(pdf_html) => {
                let pdf_options = renderer
                    .config
                    .pdf_options
                    .clone()
                    .map(|val| Some(val.to_print_to_pdf_options()))
                    .unwrap_or_default();
                Some(
                    pdf::sync::PdfRenderer::render_pdf(pdf_html, pdf_options).map_err(|e| {
                        Error::UnexpectedError(format!(
                            "Error during html_to_pdf conversion: {}",
                            e
                        ))
                    })?,
                )
            }
            None => None,
        };

        let generated_report_bytes = GeneratedReportsBytes {
            bytes_pdf,
            bytes_html: rendered.html.into_bytes(),
            bytes_json: rendered.json,
        };

        Ok((generated_report_bytes, rendered.results_hash))
    }

    /// The JSON and HTML of a report, and the HTML its PDF is printed from.
    ///
    /// The reports are turned into template variables once, each computed
    /// report dropped as soon as it is, and the templates render from those
    /// variables without copying them: a report over every contest of an
    /// election with thousands of contests is hundreds of megabytes of
    /// variables.
    #[instrument(err, skip_all)]
    fn render_report_text(
        &self,
        renderer: &ReportRenderer<'_>,
        reports: &[ReportData],
        enable_pdfs: bool,
        election_hash: Option<String>,
        areas: &AreaNodes<'_>,
        is_consolidated: bool,
    ) -> Result<RenderedReport> {
        let config = &renderer.config;
        let mut execution_annotations = config.execution_annotations.clone();

        let computed_reports =
            self.compute_election_reports(reports, areas, is_consolidated, &renderer.elections)?;
        let reports_value = computed_reports
            .into_iter()
            .map(|report| serde_json::to_value(&report))
            .collect::<serde_json::Result<Vec<Value>>>()?;
        let mut template_vars = TemplateData {
            execution_annotations: execution_annotations.clone(),
            reports: vec![],
        }
        .to_map()
        .map_err(|err| Error::UnexpectedError(format!("serialization error: {err:?}")))?;
        template_vars.insert(REPORTS_VAR.to_string(), Value::Array(reports_value));

        let json = serde_json::to_vec(&template_vars)?;

        // Hash the json results
        let results_hash = if let Some(election_hash) = election_hash {
            election_hash
        } else {
            hash_b64(&json).map_err(|err| {
                Error::UnexpectedError(format!("Error hashing the results file: {err:?}"))
            })?
        };

        // The templates also get the results hash.
        execution_annotations.insert("results_hash".to_string(), results_hash.clone());
        template_vars.insert(
            EXECUTION_ANNOTATIONS_VAR.to_string(),
            serde_json::to_value(&execution_annotations)?,
        );
        let templates = renderer.templates(common_election_id(reports));
        for (name, value) in &templates.time_variables {
            template_vars
                .entry(name.clone())
                .or_insert_with(|| value.clone());
        }

        let mut user_variables = TemplateVariables::new(template_vars);
        let rendered_user_template = render_copies(
            &templates.user_templates,
            REPORT_CONTENT,
            &mut user_variables,
            config.copies.unwrap_or(1),
        )?;
        drop(user_variables);

        let render_system = |variables: Map<String, Value>| -> Result<String> {
            templates
                .system_template
                .render_variables(SYSTEM_TEMPLATE, &TemplateVariables::new(variables))
                .map_err(template_error)
        };
        let system_variables = |rendered_user_template: String| {
            let mut variables = Map::new();
            variables.insert(
                RENDERED_USER_TEMPLATE.to_string(),
                Value::String(rendered_user_template),
            );
            add_system_variables(&mut variables, config, &templates.time_variables);
            variables
        };

        // The PDF is printed from the same HTML, unless the pipe's extra
        // data names a user template of its own, which the HTML then shows.
        let pdf_has_own_variables = config.extra_data.get(RENDERED_USER_TEMPLATE).is_some();
        let pdf_html = if enable_pdfs && pdf_has_own_variables {
            let mut variables = system_variables(rendered_user_template.clone());
            variables.insert(
                RENDERED_USER_TEMPLATE.to_string(),
                Value::String(rendered_user_template.clone()),
            );
            Some(render_system(variables)?)
        } else {
            None
        };
        let html = render_system(system_variables(rendered_user_template))?;
        let pdf_html = match (enable_pdfs, pdf_html) {
            (false, _) => None,
            (true, Some(pdf_html)) => Some(pdf_html),
            (true, None) => Some(html.clone()),
        };

        Ok(RenderedReport {
            json,
            html,
            pdf_html,
            results_hash,
        })
    }

    #[instrument(skip(self))]
    pub fn has_aggregate(
        &self,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: &Uuid,
    ) -> bool {
        let base_path = PipeInputs::build_path(
            &self
                .pipe_inputs
                .cli
                .output_dir
                .as_path()
                .join(PipeNameOutputDir::DoTally.as_ref()),
            election_id,
            contest_id,
            Some(area_id.clone()).as_ref(),
        );
        let aggregate_path = base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        aggregate_path.exists() && aggregate_path.is_dir()
    }

    #[instrument(err, skip(self))]
    pub(super) fn read_contest_result(
        &self,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: Option<&Uuid>,
        is_aggregate: bool,
        tally_sheet_id: Option<String>,
    ) -> Result<ContestResult> {
        let mut base_path = PipeInputs::build_path(
            &self
                .pipe_inputs
                .cli
                .output_dir
                .as_path()
                .join(PipeNameOutputDir::DoTally.as_ref()),
            election_id,
            contest_id,
            area_id,
        );
        if let Some(tally_sheet) = tally_sheet_id.clone() {
            base_path = PipeInputs::build_tally_sheet_path(&base_path, &tally_sheet);
        }

        if is_aggregate {
            base_path = base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        }

        let path = base_path.join(OUTPUT_CONTEST_RESULT_FILE);

        let file = fs::File::open(&path).map_err(|e| Error::FileAccess(path.clone(), e))?;

        let contest_result: ContestResult = parse_file(file)?;

        Ok(contest_result)
    }

    #[instrument(err, skip(self))]
    pub(super) fn read_winners(
        &self,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: Option<&Uuid>,
        is_aggregate: bool,
        tally_sheet_id: Option<String>,
    ) -> Result<Vec<WinnerResult>> {
        let mut base_path = PipeInputs::build_path(
            &self
                .pipe_inputs
                .cli
                .output_dir
                .as_path()
                .join(PipeNameOutputDir::MarkWinners.as_ref()),
            election_id,
            contest_id,
            area_id,
        );

        if let Some(tally_sheet) = tally_sheet_id.clone() {
            base_path = PipeInputs::build_tally_sheet_path(&base_path, &tally_sheet);
        }

        if is_aggregate {
            base_path = base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        }

        let path = base_path.join(OUTPUT_WINNERS);

        let file = fs::File::open(&path).map_err(|error| Error::FileAccess(path.clone(), error))?;

        let res: Vec<WinnerResult> = parse_file(file)?;

        Ok(res)
    }

    /// Every report of every election at once. Prefer
    /// [`GenerateReports::election_results`], which reads them in chunks.
    #[instrument(err, skip(self))]
    pub fn read_reports(&self) -> Result<Vec<ElectionReportDataComputed>> {
        self.election_results()?
            .iter()
            .map(|election| election.read_all())
            .collect()
    }

    #[instrument(err, skip_all)]
    fn read_breakdowns(
        &self,
        election_id: &Uuid,
        election_name: &str,
        election_alias: &str,
        election_description: &str,
        election_dates: &Option<StringifiedPeriodDates>,
        election_annotations: &HashMap<String, String>,
        election_event_annotations: &HashMap<String, String>,
        contest_id: Option<&Uuid>,
        contest: &Contest,
        area_id: Option<&Uuid>,
        area: &Option<BasicArea>,
        is_aggregate: bool,
        tally_sheet_id: Option<String>,
    ) -> Result<Vec<ReportData>> {
        // read contest results
        let mut contest_base_path = PipeInputs::build_path(
            &self
                .pipe_inputs
                .cli
                .output_dir
                .as_path()
                .join(PipeNameOutputDir::DoTally.as_ref()),
            election_id,
            contest_id,
            area_id,
        );
        let mut winners_base_path = PipeInputs::build_path(
            &self
                .pipe_inputs
                .cli
                .output_dir
                .as_path()
                .join(PipeNameOutputDir::MarkWinners.as_ref()),
            election_id,
            contest_id,
            area_id,
        );
        if let Some(tally_sheet) = tally_sheet_id.clone() {
            contest_base_path =
                PipeInputs::build_tally_sheet_path(&contest_base_path, &tally_sheet);
            winners_base_path =
                PipeInputs::build_tally_sheet_path(&winners_base_path, &tally_sheet);
        }

        if is_aggregate {
            contest_base_path =
                contest_base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
            winners_base_path =
                winners_base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        }
        let contest_base_breakdown_path = contest_base_path.join(OUTPUT_BREAKDOWNS_FOLDER);
        let winners_base_breakdown_path = winners_base_path.join(OUTPUT_BREAKDOWNS_FOLDER);

        if !contest_base_breakdown_path.exists()
            || !contest_base_breakdown_path.is_dir()
            || !winners_base_breakdown_path.exists()
            || !winners_base_breakdown_path.is_dir()
        {
            return Ok(vec![]);
        }
        let contest_subfolders = list_subfolders(&contest_base_breakdown_path);

        let mut reports: Vec<ReportData> = vec![];

        for subfolder in contest_subfolders {
            let contest_results_file_path = subfolder.join(OUTPUT_CONTEST_RESULT_FILE);
            let contest_results_file = fs::File::open(&contest_results_file_path)
                .map_err(|e| Error::FileAccess(contest_results_file_path.clone(), e))?;
            let contest_result: ContestResult = parse_file(contest_results_file)?;

            let subfolder_name = subfolder.file_name().unwrap();
            let winners_subfolder = winners_base_breakdown_path.join(subfolder_name);
            let winners_file_path = winners_subfolder.join(OUTPUT_WINNERS);
            let winners_file = fs::File::open(&winners_file_path)
                .map_err(|e| Error::FileAccess(winners_file_path.clone(), e))?;
            let winners: Vec<WinnerResult> = parse_file(winners_file)?;

            let report = ReportData {
                election_name: election_name.to_string(),
                election_alias: election_alias.to_string(),
                election_id: election_id.to_string(),
                election_event_id: contest.election_event_id.clone(),
                tenant_id: contest.tenant_id.clone(),
                election_description: election_description.to_string(),
                election_dates: election_dates.clone(),
                election_annotations: election_annotations.clone(),
                election_event_annotations: election_event_annotations.clone(),
                contest: Some(contest.clone()),
                contest_result: Some(contest_result),
                area: area.clone(),
                winners,
                channel_type: Some(subfolder_name.to_string_lossy().into_owned()),
                election_results: None,
            };
            reports.push(report);
        }
        Ok(reports)
    }

    /// Writes the report of one contest, or one of its areas, with its
    /// breakdowns, and returns the report's data without the breakdowns.
    #[instrument(err, skip_all)]
    fn make_report(
        &self,
        renderer: &ReportRenderer<'_>,
        election_input: &InputElectionConfig,
        contest_input: &InputContestConfig,
        area: Option<BasicArea>,
        is_aggregate: bool,
        tally_sheet_id: Option<String>,
        areas: &AreaNodes<'_>,
    ) -> Result<ReportData> {
        let election_id = &election_input.id;
        let contest_id = Some(&contest_input.id);
        let contest = &contest_input.contest;
        let area_id = area
            .as_ref()
            .map(|value| Uuid::parse_str(&value.id))
            .transpose()
            .map_err(|err| Error::UnexpectedError(format!("{}", err)))?;
        let contest_result = self.read_contest_result(
            election_id,
            contest_id,
            area_id.as_ref(),
            is_aggregate,
            tally_sheet_id.clone(),
        )?;

        let winners = self.read_winners(
            election_id,
            contest_id,
            area_id.as_ref(),
            is_aggregate,
            tally_sheet_id.clone(),
        )?;

        let breakdowns = self.read_breakdowns(
            election_id,
            &election_input.name,
            &election_input.alias,
            &election_input.description,
            &election_input.dates,
            &election_input.annotations,
            &election_input.election_event_annotations,
            contest_id,
            contest,
            area_id.as_ref(),
            &area,
            is_aggregate,
            tally_sheet_id.clone(),
        )?;

        let report = ReportData {
            election_name: election_input.name.clone(),
            election_alias: election_input.alias.clone(),
            election_id: election_id.to_string(),
            election_event_id: contest.election_event_id.clone(),
            tenant_id: contest.tenant_id.clone(),
            election_description: election_input.description.clone(),
            election_dates: election_input.dates.clone(),
            election_annotations: election_input.annotations.clone(),
            election_event_annotations: election_input.election_event_annotations.clone(),
            contest: Some(contest.clone()),
            contest_result: Some(contest_result),
            area,
            winners,
            channel_type: None,
            election_results: None,
        };

        let mut combined: Vec<ReportData> = vec![report];
        combined.extend(breakdowns);

        self.write_report(
            renderer,
            election_id,
            contest_id,
            area_id.as_ref(),
            &combined,
            is_aggregate,
            tally_sheet_id,
            renderer.config.enable_pdfs,
            false,
            None,
            areas,
            false,
        )?;

        combined.truncate(1);
        combined
            .pop()
            .ok_or_else(|| Error::UnexpectedError("Missing contest report".to_string()))
    }

    /// Writes the reports of every contest of one area: the area-contest
    /// reports (with their tally sheets and aggregate), then the area report
    /// with all of them. Returns the area report's data when
    /// `keep_reports` is set, for the consolidated report.
    #[instrument(err, skip_all)]
    fn make_area_reports(
        &self,
        renderer: &ReportRenderer<'_>,
        election_input: &InputElectionConfig,
        area_contests: &InputConfigAreaContest,
        result_hash: &str,
        areas: &AreaNodes<'_>,
        keep_reports: bool,
    ) -> Result<Vec<ReportData>> {
        let mark_winners_dir = self
            .pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::MarkWinners.as_ref());
        let area_config: &InputAreaConfig = area_contests.area;
        let area_reports = area_contests
            .contests
            .par_iter()
            .map(|(contest_input, area_input)| -> Result<ReportData> {
                let base_tally_sheet_path = PipeInputs::build_path(
                    &mark_winners_dir,
                    &area_input.election_id,
                    Some(&area_input.contest_id),
                    Some(&area_input.id),
                );
                let tally_sheet_ids = list_tally_sheet_subfolders(&base_tally_sheet_path)
                    .iter()
                    .map(|tally_sheet_path| -> Result<String> {
                        PipeInputs::get_tally_sheet_id_from_path(&tally_sheet_path).ok_or(
                            Error::UnexpectedError("Can't read tally sheet id from path".into()),
                        )
                    })
                    .collect::<Result<Vec<String>>>()?;
                for tally_sheet_id in tally_sheet_ids {
                    self.make_report(
                        renderer,
                        election_input,
                        contest_input,
                        Some(area_input.area.clone().into()),
                        false,
                        Some(tally_sheet_id),
                        areas,
                    )?;
                }

                if self.has_aggregate(&election_input.id, Some(&contest_input.id), &area_input.id) {
                    self.make_report(
                        renderer,
                        election_input,
                        contest_input,
                        Some(area_input.area.clone().into()),
                        true,
                        None,
                        areas,
                    )?;
                }

                let mut report = self.make_report(
                    renderer,
                    election_input,
                    contest_input,
                    Some(area_input.area.clone().into()),
                    false,
                    None,
                    areas,
                )?;
                // The area report names the area as its group does.
                report.area = Some(area_config.area.clone().into());
                Ok(report)
            })
            .collect::<Result<Vec<ReportData>>>()?;

        self.write_report(
            renderer,
            &election_input.id,
            None,
            Some(&area_config.id),
            &area_reports,
            false,
            None,
            renderer.config.enable_pdfs,
            true,
            Some(result_hash.to_string()),
            areas,
            false,
        )?;

        Ok(if keep_reports { area_reports } else { vec![] })
    }

    #[instrument(err, skip(self, renderer, reports, areas), err)]
    fn write_report(
        &self,
        renderer: &ReportRenderer<'_>,
        election_id: &Uuid,
        contest_id: Option<&Uuid>,
        area_id: Option<&Uuid>,
        reports: &[ReportData],
        is_aggregate: bool,
        tally_sheet_id: Option<String>,
        enable_pdfs: bool,
        area_based: bool,
        election_hash: Option<String>,
        areas: &AreaNodes<'_>,
        is_consolidated: bool,
    ) -> Result<String> {
        let (reports, result_hash) = self.render_report(
            renderer,
            reports,
            enable_pdfs,
            election_hash,
            areas,
            is_consolidated.clone(),
        )?;

        let mut base_path = match area_based {
            true => {
                PipeInputs::build_path_by_area(&self.output_dir, election_id, contest_id, area_id)
            }
            false => match is_consolidated {
                true => PipeInputs::build_consolidated_report_path(&self.output_dir, election_id),
                false => PipeInputs::build_path(&self.output_dir, election_id, contest_id, area_id),
            },
        };

        if let Some(tally_sheet) = tally_sheet_id.clone() {
            base_path = PipeInputs::build_tally_sheet_path(&base_path, &tally_sheet);
        }

        if is_aggregate {
            base_path = base_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        }

        fs::create_dir_all(&base_path)?;

        if let Some(bytes_pdf) = reports.bytes_pdf.clone() {
            let pdf_path = base_path.join(OUTPUT_PDF);
            let mut pdf_file = OpenOptions::new()
                .write(true)
                .truncate(true)
                .create(true)
                .open(pdf_path)?;
            pdf_file.write_all(&bytes_pdf)?;
        };

        let (html_path, json_path) = match is_consolidated {
            true => (OUTPUT_ALL_AREAS_HTML, OUTPUT_ALL_AREAS_JSON),
            false => (OUTPUT_HTML, OUTPUT_JSON),
        };

        let html_path = base_path.join(html_path);
        let mut html_file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .open(html_path)?;
        html_file.write_all(&reports.bytes_html)?;

        let json_path = base_path.join(json_path);
        let mut json_file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .open(json_path)?;
        json_file.write_all(&reports.bytes_json)?;

        if let Some(stamp) = &renderer.config.configuration {
            write_folder_manifest(&base_path, &renderer.config.tally_type.to_string(), stamp)?;
        }

        Ok(result_hash)
    }
}

/// The contest order of an election's reports.
#[derive(Debug, Default)]
pub(super) struct ContestOrder {
    pub(super) contests_order: ContestsOrder,
    /// Each contest's position in the election's contest list.
    pub(super) positions: HashMap<String, usize>,
}

impl ContestOrder {
    pub(super) fn of_election(election: &InputElectionConfig) -> Self {
        ContestOrder {
            contests_order: election
                .presentation
                .as_ref()
                .and_then(|presentation| presentation.contests_order.clone())
                .unwrap_or_default(),
            positions: election
                .contest_list
                .iter()
                .enumerate()
                .map(|(position, contest)| (contest.id.to_string(), position))
                .collect(),
        }
    }
}

/// An election's areas by id.
pub(super) type AreaNodes<'a> = HashMap<&'a str, &'a TreeNodeArea>;

pub(super) fn area_nodes(areas: &[TreeNodeArea]) -> AreaNodes<'_> {
    areas.iter().map(|area| (area.id.as_str(), area)).collect()
}

fn borrow_areas(areas_map: &HashMap<String, TreeNodeArea>) -> AreaNodes<'_> {
    areas_map
        .iter()
        .map(|(id, area)| (id.as_str(), area))
        .collect()
}

/// An election of the run, as its reports need it.
struct ReportElection<'a> {
    input: &'a InputElectionConfig,
    contest_order: ContestOrder,
}

impl<'a> ReportElection<'a> {
    /// The contests whose areas make up those of a report: every contest of
    /// the election for the election's own report, and none for an area's
    /// report, which covers that area only.
    fn covered_contests(&self, report: &ReportData) -> Vec<&'a InputContestConfig> {
        match (&report.area, &report.contest) {
            (Some(_), _) => vec![],
            (None, Some(contest)) => self
                .contest_order
                .positions
                .get(&contest.id)
                .and_then(|&position| self.input.contest_list.get(position))
                .into_iter()
                .collect(),
            (None, None) => self.input.contest_list.iter().collect(),
        }
    }
}

/// The run's elections by id.
fn report_elections(elections: &[InputElectionConfig]) -> HashMap<String, ReportElection<'_>> {
    elections
        .iter()
        .map(|election| {
            (
                election.id.to_string(),
                ReportElection {
                    input: election,
                    contest_order: ContestOrder::of_election(election),
                },
            )
        })
        .collect()
}

/// The election that all the reports are about, if there is one.
fn common_election_id(reports: &[ReportData]) -> Option<&str> {
    let first = reports.first()?;
    reports
        .iter()
        .all(|report| report.election_id == first.election_id)
        .then_some(first.election_id.as_str())
}

const REPORT_CONTENT: &str = "report_content";
const SYSTEM_TEMPLATE: &str = "system_template";
/// The variable of the system template that holds the rendered report.
const RENDERED_USER_TEMPLATE: &str = "rendered_user_template";
/// What precedes the rendered report content in the user template: reports
/// have always started with the blank line that followed the license header
/// of the template that included the content as a partial.
const REPORT_BASE_PREFIX: &str = "\n";

/// The texts [`GenerateReports::render_report_text`] renders.
struct RenderedReport {
    json: Vec<u8>,
    html: String,
    pdf_html: Option<String>,
    results_hash: String,
}

/// The run's templates compiled for the reports of one time zone: their
/// date helpers print in it, with the run's texts for it.
struct ReportTemplates {
    /// The variables [`add_template_time_variables`] gives those reports.
    time_variables: Map<String, Value>,
    user_templates: CompiledTemplates,
    system_template: CompiledTemplates,
}

impl ReportTemplates {
    /// `election_id` is an election of the zone, or `None` for the event's.
    fn new(config: &PipeConfigGenerateReports, election_id: Option<&str>) -> Result<Self> {
        let mut time_variables = Map::new();
        add_template_time_variables(
            &mut time_variables,
            &config.template_variables,
            &config.election_time_zones,
            election_id,
        );
        let report_content = config
            .report_content_template
            .as_deref()
            .unwrap_or(include_str!("../../resources/report_content.hbs"));
        let user_templates =
            CompiledTemplates::new([(REPORT_CONTENT, report_content)], &time_variables)
                .map_err(template_error)?;

        let mut system_variables = Map::new();
        add_system_variables(&mut system_variables, config, &time_variables);
        let system_template = CompiledTemplates::new(
            [(SYSTEM_TEMPLATE, config.system_template.as_str())],
            &system_variables,
        )
        .map_err(template_error)?;

        Ok(ReportTemplates {
            time_variables,
            user_templates,
            system_template,
        })
    }
}

/// Adds to the system template's variables the pipe's extra data and the
/// zone and texts of the report's content, for the date helpers and texts of
/// the outer template.
fn add_system_variables(
    variables: &mut Map<String, Value>,
    config: &PipeConfigGenerateReports,
    time_variables: &Map<String, Value>,
) {
    if let Value::Object(extra_data) = &config.extra_data {
        for (key, value) in extra_data {
            variables.insert(key.clone(), value.clone());
        }
    }
    for key in [
        reports::ELECTION_EVENT_TIMEZONE_VAR,
        reports::ELECTION_TIMEZONE_VAR,
        reports::TIMEZONE_TEXTS_VAR,
    ] {
        if let Some(value) = time_variables.get(key) {
            variables.insert(key.to_string(), value.clone());
        }
    }
}

/// What every report of one pipe run shares: the pipe config, its templates
/// compiled once per time zone and its elections.
struct ReportRenderer<'a> {
    config: PipeConfigGenerateReports,
    /// The templates for the reports of an election, by the election's zone.
    zone_templates: HashMap<String, ReportTemplates>,
    /// The templates for reports of several elections, or of an election
    /// without a zone: they print in the event's.
    event_templates: ReportTemplates,
    elections: HashMap<String, ReportElection<'a>>,
}

impl<'a> ReportRenderer<'a> {
    fn new(
        config: PipeConfigGenerateReports,
        elections: &'a [InputElectionConfig],
    ) -> Result<Self> {
        let event_templates = ReportTemplates::new(&config, None)?;
        let mut zone_templates = HashMap::new();
        for (election_id, zone) in &config.election_time_zones {
            if !zone_templates.contains_key(zone) {
                let templates = ReportTemplates::new(&config, Some(election_id.as_str()))?;
                zone_templates.insert(zone.clone(), templates);
            }
        }

        Ok(ReportRenderer {
            config,
            zone_templates,
            event_templates,
            elections: report_elections(elections),
        })
    }

    fn templates(&self, election_id: Option<&str>) -> &ReportTemplates {
        election_id
            .and_then(|election_id| self.config.election_time_zones.get(election_id))
            .and_then(|zone| self.zone_templates.get(zone))
            .unwrap_or(&self.event_templates)
    }
}

/// The contests of one area, each with its own entry for the area.
#[derive(Debug, Clone)]
struct InputConfigAreaContest<'a> {
    area: &'a InputAreaConfig,
    contests: Vec<(&'a InputContestConfig, &'a InputAreaConfig)>,
}

/// The areas of an election with their contests, in the order each area
/// first appears in the contest list.
fn group_contests_by_area(election_input: &InputElectionConfig) -> Vec<InputConfigAreaContest<'_>> {
    let mut positions: HashMap<Uuid, usize> = HashMap::new();
    let mut groups: Vec<InputConfigAreaContest> = vec![];
    for contest in &election_input.contest_list {
        for area in &contest.area_list {
            match positions.get(&area.id) {
                Some(&position) => groups[position].contests.push((contest, area)),
                None => {
                    positions.insert(area.id, groups.len());
                    groups.push(InputConfigAreaContest {
                        area,
                        contests: vec![(contest, area)],
                    });
                }
            }
        }
    }
    groups
}

/// Helper function to calculate percentage of a number
#[allow(clippy::cast_precision_loss, clippy::arithmetic_side_effects)]
fn percentage_of(count: u64, base: u64) -> f64 {
    let safe_base = cmp::max(1, base);

    ((count as f64) * 100.0 / (safe_base as f64)).clamp(0.0, 100.0)
}

fn participation_by_channel_rows(result: &ContestResult) -> Vec<ParticipationByChannelRow> {
    let total_channel_votes = result
        .extended_metrics
        .as_ref()
        .map(|metrics| {
            metrics
                .votes_by_channel
                .values()
                .copied()
                .fold(0u64, u64::saturating_add)
        })
        .unwrap_or_default();
    let mut rows: Vec<ParticipationByChannelRow> = result
        .extended_metrics
        .as_ref()
        .map(|metrics| {
            metrics
                .votes_by_channel
                .iter()
                .filter(|(_, total)| **total > 0)
                .map(|(channel, total)| ParticipationByChannelRow {
                    channel: channel.clone(),
                    label: channel.report_label().into_owned(),
                    total: *total,
                    percentage: percentage_of(*total, total_channel_votes),
                })
                .collect()
        })
        .unwrap_or_default();

    rows.sort_by(|left, right| left.channel.cmp(&right.channel));
    rows
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ElectionResultReport {
    pub census: u64,
    pub percentage_census: f64,
    pub total_votes: u64,
    pub percentage_total_votes: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_decline_to_vote: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percentage_total_decline_to_vote: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_blank_ballots: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percentage_total_blank_ballots: Option<f64>,
}

impl Pipe for GenerateReports {
    #[instrument(err, skip_all, name = "GenerateReports::exec")]
    fn exec(&self) -> Result<()> {
        // The config is parsed and its templates compiled once for every
        // report of this run.
        let renderer = self.report_renderer()?;
        let config = &renderer.config;
        let tally_type = config.tally_type.clone();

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
            .par_iter()
            .try_for_each(|election_input| -> Result<()> {
                let consolidated_report_policy = election_input
                    .presentation
                    .clone()
                    .and_then(|presentation| presentation.consolidated_report_policy)
                    .unwrap_or_default();
                let is_consolidated_report = tally_type == TallyType::ELECTORAL_RESULTS
                    && consolidated_report_policy == ConsolidatedReportPolicy::GENERATE;

                let areas = area_nodes(&election_input.areas);

                // One report per contest, over all its areas.
                let mut contest_reports: Vec<ReportData> = election_input
                    .contest_list
                    .par_iter()
                    .map(|contest_input| {
                        self.make_report(
                            &renderer,
                            election_input,
                            contest_input,
                            None,
                            false,
                            None,
                            &areas,
                        )
                    })
                    .collect::<Result<Vec<ReportData>>>()?;

                // add summary election report
                let election_census = election_input.clone().census;
                let total_votes = election_input.total_votes.clone();

                let is_decline_to_vote_enabled = multi_contest_encrypt
                    && election_input
                        .presentation
                        .clone()
                        .and_then(|p| p.decline_to_vote_policy)
                        == Some(DeclineToVotePolicy::ENABLED);

                let total_decline_to_vote = if is_decline_to_vote_enabled {
                    ballot_level_report(&contest_reports)
                        .and_then(|r| {
                            r.contest_result
                                .clone()
                                .map(|r| r.extended_metrics.map(|m| m.total_declined_to_vote))
                        })
                        .unwrap_or(None)
                } else {
                    None
                };

                let percentage_total_decline_to_vote =
                    total_decline_to_vote.map(|count| percentage_of(count, election_census));
                let percentage_total_votes = percentage_of(total_votes, election_census);
                let percentage_census = 100.0;

                let is_blank_ballots_enabled = multi_contest_encrypt
                    && election_input
                        .presentation
                        .clone()
                        .and_then(|p| p.blank_ballots_policy)
                        == Some(BlankBallotsPolicy::ENABLED);

                let total_blank_ballots = if is_blank_ballots_enabled {
                    ballot_level_report(&contest_reports)
                        .and_then(|r| {
                            r.contest_result
                                .clone()
                                .map(|r| r.extended_metrics.map(|m| m.total_blank_ballots))
                        })
                        .unwrap_or(None)
                } else {
                    None
                };

                // Percentage over total votes cast, not census: a blank
                // ballot is a valid cast ballot.
                let percentage_total_blank_ballots =
                    total_blank_ballots.map(|count| percentage_of(count, total_votes));

                let election_results = ElectionResultReport {
                    census: election_census.clone(),
                    percentage_census,
                    total_votes: total_votes.clone(),
                    percentage_total_votes,
                    total_decline_to_vote,
                    percentage_total_decline_to_vote,
                    total_blank_ballots,
                    percentage_total_blank_ballots,
                };

                let summary_election_report = contest_reports
                    .first()
                    .and_then(|r| r.contest.clone())
                    .map(|contest| ReportData {
                        election_name: election_input.name.clone(),
                        election_alias: election_input.alias.clone(),
                        election_id: election_input.id.to_string(),
                        tenant_id: contest.tenant_id.clone(),
                        election_event_id: contest.election_event_id.clone(),
                        election_description: election_input.description.to_string(),
                        election_dates: election_input.dates.clone(),
                        election_annotations: election_input.annotations.clone(),
                        election_event_annotations: election_input
                            .election_event_annotations
                            .clone(),
                        contest: None,
                        contest_result: None,
                        area: None,
                        winners: vec![],
                        channel_type: None,
                        election_results: Some(election_results),
                    });

                if (summary_election_report.is_some()) {
                    contest_reports.push(summary_election_report.unwrap());
                }

                // write report for the current election
                let result_hash = self.write_report(
                    &renderer,
                    &election_input.id,
                    None,
                    None,
                    &contest_reports,
                    false,
                    None,
                    config.enable_pdfs,
                    false,
                    None,
                    &areas,
                    false,
                )?;

                match config.get_tally_reports_policy() {
                    TallyReportsPolicy::ALL => {}
                    TallyReportsPolicy::NO_AREA_REPORTS => return Ok(()),
                }
                // Only the consolidated report needs the contest reports again.
                let contest_reports = is_consolidated_report.then_some(contest_reports);

                // Per area: one report per area-contest, then the area report
                // with all of them. Each area's reports are dropped once
                // written, unless the consolidated report needs them.
                let mut area_contests_reports: Vec<ReportData> =
                    group_contests_by_area(election_input)
                        .par_iter()
                        .map(|area_contests| {
                            self.make_area_reports(
                                &renderer,
                                election_input,
                                area_contests,
                                &result_hash,
                                &areas,
                                is_consolidated_report,
                            )
                        })
                        .collect::<Result<Vec<Vec<ReportData>>>>()?
                        .into_iter()
                        .flatten()
                        .collect();

                if let Some(contest_reports) =
                    contest_reports.filter(|_| !area_contests_reports.is_empty())
                {
                    area_contests_reports.extend(contest_reports);

                    self.write_report(
                        &renderer,
                        &election_input.id,
                        None,
                        None,
                        &area_contests_reports,
                        false,
                        None,
                        config.enable_pdfs,
                        false,
                        None,
                        &areas,
                        true,
                    )?;
                }

                Ok(())
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BasicArea {
    pub id: String,
    pub name: String,
}

impl From<AreaConfig> for BasicArea {
    fn from(item: AreaConfig) -> Self {
        BasicArea {
            id: item.id.to_string(),
            name: item.name.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReportData {
    pub election_name: String,
    pub election_alias: String,
    pub election_id: String,
    pub election_event_id: String,
    pub tenant_id: String,
    pub election_description: String,
    pub election_dates: Option<StringifiedPeriodDates>,
    pub election_annotations: HashMap<String, String>,
    pub election_event_annotations: HashMap<String, String>,
    pub contest: Option<Contest>,
    pub area: Option<BasicArea>,
    pub contest_result: Option<ContestResult>,
    pub winners: Vec<WinnerResult>,
    pub channel_type: Option<String>,
    pub election_results: Option<ElectionResultReport>,
}

/// Area annotation key holding the external registry figure of registered
/// voters. Same key as windmill's `MIRU_AREA_REGISTERED_VOTERS` with the
/// `miru:` prefix (windmill is not reachable from velvet).
pub const MIRU_AREA_REGISTERED_VOTERS_KEY: &str = "miru:registered-voters";

/// Sums `miru:registered-voters` over the given areas. Returns None when no
/// area carries a parsable value. Unparsable values are skipped with a warning.
pub fn sum_registry_registered_voters<'a>(
    areas: impl Iterator<Item = &'a TreeNodeArea>,
) -> Option<u64> {
    let mut total: Option<u64> = None;
    for area in areas {
        let Some(value) = area
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.get(MIRU_AREA_REGISTERED_VOTERS_KEY))
        else {
            continue;
        };
        let parsed = match value {
            Value::String(s) => s.trim().parse::<u64>().ok(),
            Value::Number(n) => n.as_u64(),
            _ => None,
        };
        match parsed {
            Some(n) => total = Some(total.unwrap_or(0).saturating_add(n)),
            None => warn!(
                area_id = %area.id,
                "Skipping unparsable {} annotation",
                MIRU_AREA_REGISTERED_VOTERS_KEY
            ),
        }
    }
    total
}

/// Areas whose `miru:registered-voters` make up a report's registered voters:
/// - an area report: that area;
/// - a contest (Post) report: the contest's areas;
/// - an election report without a contest: the union of the election's
///   contests' areas, each area once;
/// - an event-level report (no election): every area in the event.
pub fn registry_covered_area_ids<Id: AsRef<str>, Area>(
    area_id: Option<&str>,
    contest_id: Option<&str>,
    election_contests: Option<&[(String, Vec<String>)]>,
    areas_map: &HashMap<Id, Area>,
) -> Vec<String> {
    if let Some(area_id) = area_id {
        return vec![area_id.to_string()];
    }
    let Some(contests) = election_contests else {
        return areas_map.keys().map(|id| id.as_ref().to_string()).collect();
    };
    let mut seen = std::collections::HashSet::new();
    contests
        .iter()
        .filter(|(id, _)| contest_id.map_or(true, |contest_id| id == contest_id))
        .flat_map(|(_, area_ids)| area_ids.iter())
        .filter(|area_id| seen.insert(area_id.as_str()))
        .cloned()
        .collect()
}

/// The registered voters of a report, from the external registry: those of
/// its area, or of the areas of its `contests` (`None` for an event-level
/// report). Each report passes only the contests it is about, because an
/// election can have a report for each of hundreds of thousands of
/// area-contests.
pub(super) fn covered_registered_voters(
    area_id: Option<&str>,
    contests: Option<&[&InputContestConfig]>,
    areas: &AreaNodes<'_>,
) -> u64 {
    // An area's report covers that area alone. Listing its contest's areas
    // for each of them would take the square of their number.
    let listed_contests = contests.filter(|_| area_id.is_none());
    let contests: Option<Vec<(String, Vec<String>)>> = listed_contests.map(|contests| {
        contests
            .iter()
            .map(|contest| {
                let area_ids = contest.area_list.iter().map(|area| area.id.to_string());
                (contest.id.to_string(), area_ids.collect())
            })
            .collect()
    });
    let area_ids = registry_covered_area_ids(area_id, None, contests.as_deref(), areas);
    sum_registry_registered_voters(
        area_ids
            .iter()
            .filter_map(|id| areas.get(id.as_str()).copied()),
    )
    .unwrap_or(0)
}

#[derive(Debug, Serialize, Clone)]
pub struct ElectionReportDataComputed {
    pub election_id: String,
    pub area: Option<BasicArea>,
    pub census: u64,
    pub total_votes: u64,
    pub blank_ballots: Option<u64>,
    pub reports: Vec<ReportDataComputed>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ReportDataComputed {
    pub election_name: String,
    pub election_alias: String,
    pub election_id: String,
    pub election_event_id: String,
    pub tenant_id: String,
    pub election_description: String,
    pub election_dates: Option<StringifiedPeriodDates>,
    pub election_annotations: HashMap<String, String>,
    pub election_event_annotations: HashMap<String, String>,
    pub contest: Option<Contest>,
    pub area: Option<BasicArea>,
    pub area_annotations: HashMap<String, String>,
    pub is_aggregate: bool,
    pub tally_sheet_id: Option<String>,
    pub contest_result: Option<ContestResult>,
    pub candidate_result: Vec<CandidateResultForReport>,
    /// Plurality uses this summary table normally; an acclaimed contest uses
    /// it regardless of its configured algorithm because it has no rounds.
    #[serde(default)]
    pub show_candidate_results: bool,
    pub channel_type: Option<String>,
    pub election_results: Option<ElectionResultReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participation_by_channel: Vec<ParticipationByChannelRow>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ParticipationByChannelRow {
    pub channel: ParticipationChannel,
    pub label: String,
    pub total: u64,
    pub percentage: f64,
}

impl From<ReportDataComputed> for ReportData {
    fn from(item: ReportDataComputed) -> Self {
        ReportData {
            election_name: item.election_name.clone(),
            election_alias: item.election_alias.clone(),
            election_id: item.election_id.clone(),
            election_description: item.election_description.clone(),
            election_dates: item.election_dates.clone(),
            election_annotations: item.election_annotations.clone(),
            election_event_annotations: item.election_event_annotations.clone(),
            contest: item.contest.clone(),
            area: item.area.clone(),
            contest_result: item.contest_result.clone(),
            winners: item
                .candidate_result
                .into_iter()
                .filter_map(|winner| winner.into())
                .collect(),
            channel_type: item.channel_type.clone(),
            election_results: item.election_results.clone(),
            election_event_id: item.election_event_id.clone(),
            tenant_id: item.tenant_id.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CandidateResultForReport {
    pub candidate: Candidate,
    pub total_count: u64,
    pub percentage_votes: f64,
    pub winning_position: Option<usize>,
}

impl From<CandidateResultForReport> for Option<WinnerResult> {
    fn from(item: CandidateResultForReport) -> Self {
        let Some(winning_position) = item.winning_position.clone() else {
            return None;
        };
        Some(WinnerResult {
            candidate: item.candidate,
            total_count: item.total_count,
            winning_position,
        })
    }
}

fn report_candidates_order_policy(contest: &Contest) -> Option<CandidatesOrderPolicy> {
    let value = contest.annotations.as_ref()?.get(CONTEST_REPORT_CONFIG)?;

    match deserialize_str::<ContestReportConfig>(value) {
        Ok(config) => Some(config.candidates_order),
        Err(err) => {
            warn!("Error deserializing contest_report_config: {err:?}");
            None
        }
    }
}

fn should_show_candidate_results(contest: Option<&Contest>) -> bool {
    contest.is_some_and(|contest| {
        contest.is_acclaimed()
            || contest.get_counting_algorithm() == CountingAlgType::PluralityAtLarge
    })
}

/// Whether this report's contest is acclaimed, and so cannot answer for the
/// ballot as a whole: it has no ballots at all and reports zero.
pub(super) fn is_acclaimed_report(report: &ReportData) -> bool {
    report
        .contest
        .as_ref()
        .or_else(|| report.contest_result.as_ref().map(|result| &result.contest))
        .is_some_and(|contest| contest.is_acclaimed())
}

/// A contest whose result speaks for the whole ballot.
///
/// Ballot-level metrics (blank ballots, decline to vote) are replicated onto
/// every contest result, so any contest answers for the ballot - except an
/// acclaimed one, which has no ballots at all and reports zero. Contest order
/// comes from an unsorted directory read, so picking blindly would make the
/// election-level total depend on filesystem order.
fn ballot_level_report(reports: &[ReportData]) -> Option<&ReportData> {
    reports
        .iter()
        .find(|report| !is_acclaimed_report(report))
        .or_else(|| reports.first())
}

fn report_contest(report: &ReportDataComputed) -> Option<&Contest> {
    report
        .contest
        .as_ref()
        .or_else(|| report.contest_result.as_ref().map(|result| &result.contest))
}

pub(super) fn compare_text(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

pub(super) fn compare_report_contests(
    left: Option<&Contest>,
    right: Option<&Contest>,
    order: &ContestsOrder,
    random_contest_order: &HashMap<String, usize>,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => {
            let snapshot_order = random_contest_order
                .get(&left.id)
                .copied()
                .unwrap_or(usize::MAX)
                .cmp(
                    &random_contest_order
                        .get(&right.id)
                        .copied()
                        .unwrap_or(usize::MAX),
                );
            let configured_order = match order {
                ContestsOrder::Alphabetical => compare_text(
                    left.alias
                        .as_deref()
                        .or(left.name.as_deref())
                        .unwrap_or_default(),
                    right
                        .alias
                        .as_deref()
                        .or(right.name.as_deref())
                        .unwrap_or_default(),
                ),
                ContestsOrder::Custom => left
                    .presentation
                    .as_ref()
                    .and_then(|presentation| presentation.sort_order)
                    .unwrap_or(-1)
                    .cmp(
                        &right
                            .presentation
                            .as_ref()
                            .and_then(|presentation| presentation.sort_order)
                            .unwrap_or(-1),
                    ),
                // Result reports must not be randomized on each generation. Preserve the
                // sequence received by this report snapshot while grouping rows by contest.
                ContestsOrder::Random => Ordering::Equal,
            };

            configured_order
                .then(snapshot_order)
                .then_with(|| left.id.cmp(&right.id))
        }
    }
}

/// The report data of one report as the templates and the results tables
/// read it. `area` is the report area's node in the election's area tree,
/// and `registered_voters` those of [`covered_registered_voters`].
pub(super) fn compute_report(
    report: &ReportData,
    area: Option<&TreeNodeArea>,
    registered_voters: u64,
) -> ReportDataComputed {
    let default_area_annotations: HashMap<String, String> =
        HashMap::from([("registered_voters".to_string(), "0".to_string())]);
    let mut area_annotations: HashMap<String, String> = area
        .and_then(|area| area.annotations.clone())
        .map(|annotations| deserialize_value::<HashMap<String, String>>(annotations))
        .transpose()
        .unwrap_or(Some(default_area_annotations.clone()))
        .unwrap_or(default_area_annotations.clone());
    // "Number of Registered Voters" is the external registry figure stored
    // on the area(s), not Step's census.
    area_annotations.insert(
        "registered_voters".to_string(),
        registered_voters.to_string(),
    );
    let map_winners: HashMap<_, _> = report
        .winners
        .iter()
        .map(|winner_result| {
            (
                winner_result.candidate.id.clone(),
                winner_result.winning_position,
            )
        })
        .collect();

    // We will sort the candidates in contest_result by the same
    // criteria as in the ballot
    let mut contest_result_opt = report.contest_result.clone();
    let mut candidate_result = vec![];

    if (contest_result_opt.is_some()) {
        let mut contest_result = contest_result_opt.clone().unwrap();

        contest_result.contest.name = contest_result.contest.name.as_ref().map(|name| {
            name.split('/')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        });

        sort_candidates(
            &mut contest_result.candidate_result,
            contest_result
                .contest
                .presentation
                .clone()
                .unwrap_or_default()
                .candidates_order
                .unwrap_or_default(),
        );

        // And we will sort the candidates in candidate_result by
        // winning position
        candidate_result = contest_result
            .candidate_result
            .iter()
            .map(|candidate_result| CandidateResultForReport {
                candidate: candidate_result.candidate.clone(),
                total_count: candidate_result.total_count,
                percentage_votes: candidate_result.percentage_votes,
                winning_position: map_winners.get(&candidate_result.candidate.id).cloned(),
            })
            .collect();

        if matches!(
            report_candidates_order_policy(&contest_result.contest),
            Some(CandidatesOrderPolicy::SortByWinningPosition)
        ) {
            candidate_result.sort_by(|a, b| {
                a.winning_position
                    .unwrap_or(usize::MAX)
                    .cmp(&b.winning_position.unwrap_or(usize::MAX))
                    .then_with(|| b.total_count.cmp(&a.total_count))
                    .then_with(|| a.candidate.name.cmp(&b.candidate.name))
            });
        }
        sort_process_result_candidate_references(
            contest_result.process_results.as_mut(),
            &candidate_result,
        );
        contest_result_opt = Some(contest_result);
    }
    let participation_by_channel = contest_result_opt
        .as_ref()
        .map(participation_by_channel_rows)
        .unwrap_or_default();

    ReportDataComputed {
        election_name: report.election_name.clone(),
        election_alias: report.election_alias.clone(),
        election_id: report.election_id.clone(),
        election_event_id: report.election_event_id.clone(),
        tenant_id: report.tenant_id.clone(),
        election_description: report.election_description.clone(),
        election_dates: report.election_dates.clone(),
        election_annotations: report.election_annotations.clone(),
        election_event_annotations: report.election_event_annotations.clone(),
        contest: report.contest.clone(),
        contest_result: contest_result_opt,
        area: report.area.clone(),
        area_annotations,
        candidate_result,
        show_candidate_results: should_show_candidate_results(report.contest.as_ref()),
        is_aggregate: false,
        tally_sheet_id: None,
        channel_type: report.channel_type.clone(),
        election_results: report.election_results.clone(),
        participation_by_channel,
    }
}

fn sort_report_sections(
    reports: &mut [ReportDataComputed],
    contests_order: &ContestsOrder,
    random_contest_order: &HashMap<String, usize>,
    is_consolidated: bool,
) {
    reports.sort_by(|left, right| {
        let summary_order = if is_consolidated {
            right
                .election_results
                .is_some()
                .cmp(&left.election_results.is_some())
        } else {
            Ordering::Equal
        };

        summary_order
            .then_with(|| {
                compare_report_contests(
                    report_contest(left),
                    report_contest(right),
                    contests_order,
                    random_contest_order,
                )
            })
            .then_with(|| left.area.is_some().cmp(&right.area.is_some()))
            .then_with(|| {
                compare_text(
                    left.area
                        .as_ref()
                        .map(|area| area.name.as_str())
                        .unwrap_or_default(),
                    right
                        .area
                        .as_ref()
                        .map(|area| area.name.as_str())
                        .unwrap_or_default(),
                )
            })
            .then_with(|| left.channel_type.cmp(&right.channel_type))
    });
}

fn sort_process_result_candidate_references(
    process_results: Option<&mut serde_json::Value>,
    candidates: &[CandidateResultForReport],
) {
    let Some(name_references) = process_results
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|results| results.get_mut("name_references"))
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    let candidate_order = candidates
        .iter()
        .enumerate()
        .map(|(index, result)| (result.candidate.id.as_str(), index))
        .collect::<HashMap<_, _>>();

    name_references.sort_by_key(|reference| {
        reference
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(|id| candidate_order.get(id).copied())
            .unwrap_or(usize::MAX)
    });
}

#[instrument(skip_all)]
fn sort_candidates(candidates: &mut Vec<CandidateResult>, order_field: CandidatesOrder) {
    match order_field {
        CandidatesOrder::Alphabetical => {
            candidates.sort_by(|a, b| {
                let name_a = a
                    .candidate
                    .alias
                    .as_ref()
                    .or(a.candidate.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                let name_b = b
                    .candidate
                    .alias
                    .as_ref()
                    .or(b.candidate.name.as_ref())
                    .unwrap_or(&String::new())
                    .to_lowercase();
                name_a.cmp(&name_b)
            });
        }
        CandidatesOrder::Custom => {
            candidates.sort_by(|a, b| {
                let sort_order_a = a
                    .candidate
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                let sort_order_b = b
                    .candidate
                    .presentation
                    .as_ref()
                    .and_then(|p| p.sort_order)
                    .unwrap_or(-1);
                sort_order_a.cmp(&sort_order_b)
            });
        }

        CandidatesOrder::Random => {
            // We don't randomize in results
        }
    }
}

#[cfg(test)]
mod participation_by_channel_tests {
    use super::*;
    use crate::pipes::do_tally::ExtendedMetricsContest;
    use sequent_core::{
        ballot::{ContestPresentation, VotingStatusChannel},
        types::{
            participation::VotesByChannel, tally_sheets::VotingChannel as TallySheetVotingChannel,
        },
    };

    fn report_with_channels(
        participation_by_channel: Vec<ParticipationByChannelRow>,
    ) -> ReportDataComputed {
        ReportDataComputed {
            election_name: "Election".to_string(),
            election_alias: "Election".to_string(),
            election_id: "election-1".to_string(),
            election_event_id: "event-1".to_string(),
            tenant_id: "tenant-1".to_string(),
            election_description: String::new(),
            election_dates: None,
            election_annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            contest: None,
            area: None,
            area_annotations: HashMap::new(),
            is_aggregate: false,
            tally_sheet_id: None,
            contest_result: None,
            candidate_result: vec![],
            show_candidate_results: false,
            channel_type: None,
            election_results: None,
            participation_by_channel,
        }
    }

    fn report_for_contest(id: &str, name: &str, sort_order: i64) -> ReportDataComputed {
        let contest = Contest {
            id: id.to_string(),
            alias: Some(name.to_string()),
            presentation: Some(ContestPresentation {
                sort_order: Some(sort_order),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut report = report_with_channels(vec![]);
        report.contest = Some(contest.clone());
        report.contest_result = Some(ContestResult {
            contest,
            ..Default::default()
        });
        report
    }

    #[test]
    fn report_sections_follow_custom_contest_order() {
        for is_consolidated in [false, true] {
            let mut reports = vec![
                report_for_contest("contest-a", "A contest", 2),
                report_for_contest("contest-z", "Z contest", 1),
            ];

            sort_report_sections(
                &mut reports,
                &ContestsOrder::Custom,
                &HashMap::new(),
                is_consolidated,
            );

            assert_eq!(
                reports
                    .iter()
                    .filter_map(report_contest)
                    .map(|contest| contest.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["contest-z", "contest-a"]
            );
        }
    }

    #[test]
    fn report_section_ties_follow_election_contest_order() {
        let contest_order =
            HashMap::from([("contest-z".to_string(), 0), ("contest-a".to_string(), 1)]);

        for order in [ContestsOrder::Alphabetical, ContestsOrder::Custom] {
            let mut reports = vec![
                report_for_contest("contest-a", "Same contest", 1),
                report_for_contest("contest-z", "Same contest", 1),
            ];

            sort_report_sections(&mut reports, &order, &contest_order, true);

            assert_eq!(
                reports
                    .iter()
                    .filter_map(report_contest)
                    .map(|contest| contest.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["contest-z", "contest-a"]
            );
        }
    }

    #[test]
    fn alphabetical_report_sections_use_the_full_contest_name() {
        let mut contest_a = report_for_contest("contest-a", "Same", 1);
        contest_a.contest.as_mut().unwrap().alias = None;
        contest_a.contest.as_mut().unwrap().name = Some("Same / Zulu".to_string());
        contest_a.contest_result.as_mut().unwrap().contest.alias = None;
        contest_a.contest_result.as_mut().unwrap().contest.name = Some("Same".to_string());

        let mut contest_z = report_for_contest("contest-z", "Same", 1);
        contest_z.contest.as_mut().unwrap().alias = None;
        contest_z.contest.as_mut().unwrap().name = Some("Same / Alpha".to_string());
        contest_z.contest_result.as_mut().unwrap().contest.alias = None;
        contest_z.contest_result.as_mut().unwrap().contest.name = Some("Same".to_string());

        let mut reports = vec![contest_a, contest_z];
        sort_report_sections(
            &mut reports,
            &ContestsOrder::Alphabetical,
            &HashMap::new(),
            true,
        );

        assert_eq!(
            reports
                .iter()
                .filter_map(report_contest)
                .map(|contest| contest.id.as_str())
                .collect::<Vec<_>>(),
            vec!["contest-z", "contest-a"]
        );
    }

    #[test]
    fn random_report_sections_preserve_the_input_snapshot() {
        let mut z_area = report_for_contest("contest-z", "Z contest", 1);
        z_area.area = Some(BasicArea {
            id: "area-z".to_string(),
            name: "Area Z".to_string(),
        });
        let mut a_area = report_for_contest("contest-a", "A contest", 2);
        a_area.area = Some(BasicArea {
            id: "area-a".to_string(),
            name: "Area A".to_string(),
        });
        let mut reports = vec![a_area, z_area];
        reports.push(report_for_contest("contest-z", "Z contest", 1));
        reports.push(report_for_contest("contest-a", "A contest", 2));
        let random_contest_order =
            HashMap::from([("contest-z".to_string(), 0), ("contest-a".to_string(), 1)]);

        sort_report_sections(
            &mut reports,
            &ContestsOrder::Random,
            &random_contest_order,
            true,
        );

        assert_eq!(
            reports
                .iter()
                .filter_map(report_contest)
                .map(|contest| contest.id.as_str())
                .collect::<Vec<_>>(),
            vec!["contest-z", "contest-z", "contest-a", "contest-a"]
        );
        assert_eq!(
            reports
                .iter()
                .map(|report| report.area.is_some())
                .collect::<Vec<_>>(),
            vec![false, true, false, true]
        );
    }

    #[test]
    fn report_candidates_only_use_result_rank_when_explicitly_configured() {
        let mut contest = Contest::default();
        assert!(report_candidates_order_policy(&contest).is_none());

        let config = ContestReportConfig {
            candidates_order: CandidatesOrderPolicy::SortByWinningPosition,
        };
        contest.annotations = Some(HashMap::from([(
            CONTEST_REPORT_CONFIG.to_string(),
            serde_json::to_string(&config).unwrap(),
        )]));

        assert!(matches!(
            report_candidates_order_policy(&contest),
            Some(CandidatesOrderPolicy::SortByWinningPosition)
        ));

        contest.annotations = Some(HashMap::from([(
            CONTEST_REPORT_CONFIG.to_string(),
            "{invalid".to_string(),
        )]));
        assert!(report_candidates_order_policy(&contest).is_none());
    }

    #[test]
    fn preferential_report_references_follow_candidate_order_and_retain_unknowns() {
        let candidate_result = ["candidate-z", "candidate-a"]
            .into_iter()
            .map(|id| CandidateResultForReport {
                candidate: Candidate {
                    id: id.to_string(),
                    ..Default::default()
                },
                total_count: 0,
                percentage_votes: 0.0,
                winning_position: None,
            })
            .collect::<Vec<_>>();
        let mut process_results = serde_json::json!({
            "name_references": [
                { "id": "candidate-a", "name": "A" },
                { "id": "process-only-1", "name": "One" },
                { "id": "candidate-z", "name": "Z" },
                { "id": "process-only-2", "name": "Two" }
            ],
            "rounds": []
        });

        sort_process_result_candidate_references(Some(&mut process_results), &candidate_result);

        assert_eq!(
            process_results["name_references"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|reference| reference["id"].as_str())
                .collect::<Vec<_>>(),
            vec![
                "candidate-z",
                "candidate-a",
                "process-only-1",
                "process-only-2"
            ]
        );
    }

    #[test]
    fn built_in_preferential_report_uses_ordered_name_references() {
        let variables = serde_json::json!({
            "reports": [{
                "contest": {
                    "counting_algorithm": "instant-runoff"
                },
                "contest_result": {
                    "process_results": {
                        "round_count": 1,
                        "max_rounds": 2,
                        "name_references": [
                            { "id": "candidate-z", "name": "Z ordered candidate" },
                            { "id": "candidate-a", "name": "A ordered candidate" },
                            { "id": "candidate-missing", "name": "Missing ordered candidate" }
                        ],
                        "rounds": [{
                            "active_candidates_count": 2,
                            "active_ballots_count": 2,
                            "exhausted_ballots_count": 0,
                            "candidates_wins": {
                                "candidate-a": {
                                    "wins": 1,
                                    "transference": 0,
                                    "percentage": 50.0
                                },
                                "candidate-z": {
                                    "wins": 7,
                                    "transference": 3,
                                    "percentage": 87.5
                                }
                            }
                        }]
                    }
                },
                "candidate_result": []
            }]
        });
        let serde_json::Value::Object(variables) = variables else {
            panic!("report variables must be an object");
        };

        let rendered = reports::render_template_text(
            include_str!("../../resources/report_content.hbs"),
            variables,
        )
        .unwrap();

        let candidate_z = rendered.find("Z ordered candidate").unwrap();
        let candidate_a = rendered.find("A ordered candidate").unwrap();
        let candidate_missing = rendered.find("Missing ordered candidate").unwrap();
        assert!(candidate_z < candidate_a && candidate_a < candidate_missing);
        assert!(rendered.contains("<th>Candidate</th>"));
        assert!(!rendered.contains("<th>Candidate ID</th>"));

        let candidate_z_row = rendered[candidate_z..].split("</tr>").next().unwrap();
        assert!(candidate_z_row.contains("<td>7</td>"));
        assert!(candidate_z_row.contains("<td>3</td>"));
        assert!(candidate_z_row.contains("<td>87.50%</td>"));
        assert!(!candidate_z_row.contains("<td>n/a</td>"));

        let missing_row = rendered[candidate_missing..].split("</tr>").next().unwrap();
        assert_eq!(missing_row.matches("<td>n/a</td>").count(), 3);
    }

    #[test]
    fn builds_ordered_rows_with_total_vote_percentages_and_future_channel_fallbacks() {
        let result = ContestResult {
            census: 20,
            extended_metrics: Some(ExtendedMetricsContest {
                votes_by_channel: VotesByChannel::from([
                    (ParticipationChannel::Unknown("AA".to_string()), 1),
                    (ParticipationChannel::Unknown("A_B".to_string()), 1),
                    (
                        ParticipationChannel::Unknown("FUTURE_CHANNEL".to_string()),
                        2,
                    ),
                    (VotingStatusChannel::ONLINE.into(), 5),
                    (TallySheetVotingChannel::PAPER.into(), 3),
                    (TallySheetVotingChannel::POSTAL.into(), 0),
                ]),
                ..Default::default()
            }),
            ..Default::default()
        };

        let rows = participation_by_channel_rows(&result);

        assert_eq!(
            rows.iter()
                .map(|row| row.channel.as_str())
                .collect::<Vec<_>>(),
            vec!["ONLINE", "PAPER", "AA", "A_B", "FUTURE_CHANNEL"]
        );
        assert_eq!(rows[0].percentage, percentage_of(5, 12));
        assert_eq!(rows[1].percentage, percentage_of(3, 12));
        assert_eq!(rows[4].label, "Future Channel");
    }

    #[test]
    fn channel_percentages_use_total_channel_votes_independently_of_census() {
        for census in [0, 1, 100] {
            let result = ContestResult {
                census,
                extended_metrics: Some(ExtendedMetricsContest {
                    votes_by_channel: VotesByChannel::from([
                        (VotingStatusChannel::ONLINE.into(), 3),
                        (TallySheetVotingChannel::PAPER.into(), 1),
                    ]),
                    ..Default::default()
                }),
                ..Default::default()
            };

            let rows = participation_by_channel_rows(&result);

            assert_eq!(rows[0].percentage, 75.0);
            assert_eq!(rows[1].percentage, 25.0);
        }
    }

    #[test]
    fn serializes_channel_participation_into_report_json() {
        let report = report_with_channels(vec![ParticipationByChannelRow {
            channel: VotingStatusChannel::ONLINE.into(),
            label: "Online".to_string(),
            total: 5,
            percentage: 25.0,
        }]);
        let json = serde_json::to_value(TemplateData {
            execution_annotations: HashMap::new(),
            reports: vec![report],
        })
        .unwrap();

        assert_eq!(
            json["reports"][0]["participation_by_channel"][0]["channel"],
            "ONLINE"
        );
        assert_eq!(
            json["reports"][0]["participation_by_channel"][0]["total"],
            5
        );
        assert_eq!(
            json["reports"][0]["participation_by_channel"][0]["percentage"],
            25.0
        );
    }

    #[test]
    fn renders_channel_participation_in_the_built_in_and_default_html_pdf_templates() {
        let variables = serde_json::json!({
            "reports": [{
                "election_name": "Election",
                "contest": {
                    "name": "Contest",
                    "description": "",
                    "counting_algorithm": "other",
                    "min_votes": 0,
                    "max_votes": 1
                },
                "contest_result": {},
                "candidate_result": [],
                "participation_by_channel": [{
                    "channel": "ONLINE",
                    "label": "Online",
                    "total": 5,
                    "percentage": 25.0
                }]
            }]
        });
        let serde_json::Value::Object(variables) = variables else {
            panic!("report variables must be an object");
        };

        for template in [
            include_str!("../../resources/report_content.hbs"),
            include_str!(
                "../../../../../.devcontainer/minio/public-assets/electoral_results_user.hbs"
            ),
        ] {
            let rendered = reports::render_template_text(template, variables.clone()).unwrap();

            assert!(rendered.contains("Participation by channel"));
            assert!(rendered.contains("Online"));
            assert!(rendered.contains("25.0%"));
        }
    }

    fn render_both_templates(variables: serde_json::Value) -> Vec<String> {
        let serde_json::Value::Object(variables) = variables else {
            panic!("report variables must be an object");
        };
        [
            include_str!("../../resources/report_content.hbs"),
            include_str!(
                "../../../../../.devcontainer/minio/public-assets/electoral_results_user.hbs"
            ),
        ]
        .into_iter()
        .map(|template| reports::render_template_text(template, variables.clone()).unwrap())
        .collect()
    }

    fn contest_report(counting_algorithm: &str, is_acclaimed: bool) -> serde_json::Value {
        serde_json::json!({
            "reports": [{
                "election_name": "Election",
                "contest": {
                    "name": "Contest",
                    "description": "",
                    "counting_algorithm": counting_algorithm,
                    "is_acclaimed": is_acclaimed,
                    "min_votes": 0,
                    "max_votes": 1
                },
                "contest_result": {},
                "show_candidate_results": is_acclaimed || counting_algorithm == "plurality-at-large",
                "candidate_result": [{
                    "candidate": {"name": "Alice"},
                    "total_count": 7,
                    "percentage_votes": 70.0,
                    "winning_position": 1
                }]
            }]
        })
    }

    /// The candidate table is the point of the report. A gate that silently
    /// stops matching - an `eq` in subexpression position, say - would empty
    /// every plurality report without failing anything else.
    #[test]
    fn renders_the_candidate_table_for_a_plurality_contest() {
        for rendered in render_both_templates(contest_report("plurality-at-large", false)) {
            assert!(
                rendered.contains("Candidate result"),
                "missing candidate table"
            );
            assert!(rendered.contains("Alice"));
            assert!(rendered.contains("Participation"));
            assert!(!rendered.contains("Won by acclamation"));
        }
    }

    /// An acclaimed contest keeps its candidate table but drops participation,
    /// which would otherwise be a wall of zeros with no explanation.
    #[test]
    fn renders_acclamation_note_without_participation_for_an_acclaimed_contest() {
        for counting_algorithm in ["plurality-at-large", "instant-runoff"] {
            for rendered in render_both_templates(contest_report(counting_algorithm, true)) {
                assert!(rendered.contains("Won by acclamation"));
                assert!(
                    rendered.contains("Candidate result"),
                    "missing candidate table for {counting_algorithm}"
                );
                assert!(rendered.contains("Alice"));
                assert!(
                    !rendered.contains("Total number of votes counted"),
                    "acclaimed contests must not show participation"
                );
            }
        }
    }

    #[test]
    fn candidate_summary_policy_includes_acclaimed_preferential_contests() {
        let preferential = Contest {
            counting_algorithm: Some(CountingAlgType::InstantRunoff),
            ..Contest::default()
        };
        let acclaimed_preferential = Contest {
            is_acclaimed: Some(true),
            ..preferential.clone()
        };

        assert!(!should_show_candidate_results(Some(&preferential)));
        assert!(should_show_candidate_results(Some(&acclaimed_preferential)));
        assert!(!should_show_candidate_results(None));
    }
}

#[cfg(test)]
mod report_render_timezones_tests {
    use super::*;
    use crate::cli::{state::Stage, CliRun};
    use crate::config::PipeConfig;
    use crate::pipes::pipe_name::PipeName;
    use serde_json::json;

    fn report(election_id: &str) -> ReportData {
        ReportData {
            election_name: election_id.into(),
            election_alias: election_id.into(),
            election_id: election_id.into(),
            election_event_id: "event".into(),
            tenant_id: "tenant".into(),
            election_description: String::new(),
            election_dates: None,
            election_annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            contest: None,
            area: None,
            contest_result: None,
            winners: vec![],
            channel_type: None,
            election_results: None,
        }
    }

    fn renderer(with_timezones: bool) -> GenerateReports {
        let mut config = PipeConfigGenerateReports {
            report_content_template: Some(
                r#"<p id="content-time">{{datetime_zone "2028-04-09T00:00:00Z" output_format="%H:%M"}}</p>"#.into(),
            ),
            system_template: r#"<main><p id="outer-time">{{datetime_zone "2028-04-09T00:00:00Z" output_format="%H:%M"}}</p>{{{rendered_user_template}}}</main>"#.into(),
            ..Default::default()
        };
        if with_timezones {
            config.template_variables = json!({
                "electionEventTimezone": "Europe/Madrid",
                "electionTimezone": "UTC",
                "timezoneTexts": {
                    "defaults": {
                        "timezones.abbrDaylight.Atlantic/Canary": "WEST",
                        "timezones.abbrDaylight.Europe/Madrid": "CEST"
                    },
                    "overrides": {}
                }
            })
            .as_object()
            .unwrap()
            .clone();
            config.election_time_zones = HashMap::from([
                ("office".into(), "Atlantic/Canary".into()),
                ("another-office".into(), "Asia/Manila".into()),
            ]);
            // An arbitrary outer-template field must not replace the resolved report zone.
            config.extra_data = json!({"electionTimezone": "Asia/Tokyo"});
        }
        GenerateReports::new(PipeInputs {
            cli: CliRun {
                stage: "main".into(),
                pipe_id: "reports".into(),
                config: PathBuf::new(),
                input_dir: PathBuf::new(),
                output_dir: PathBuf::new(),
            },
            root_path_config: PathBuf::new(),
            root_path_ballots: PathBuf::new(),
            root_path_tally_sheets: PathBuf::new(),
            root_path_database: PathBuf::new(),
            stage: Stage {
                name: "main".into(),
                current_pipe: Some(PipeName::GenerateReports),
                previous_pipe: None,
                pipeline: vec![PipeConfig {
                    id: "reports".into(),
                    pipe: PipeName::GenerateReports,
                    config: Some(serde_json::to_value(config).unwrap()),
                }],
            },
            election_list: vec![],
        })
    }

    #[test]
    fn reports_of_one_election_render_its_zone_in_content_and_outer_template() {
        let (bytes, hash) = renderer(true)
            .generate_report(
                vec![report("office"), report("office")],
                false,
                Some("election-hash".into()),
                &HashMap::new(),
                false,
            )
            .unwrap();
        let html = String::from_utf8(bytes.bytes_html).unwrap();
        assert!(
            html.contains(r#"id="content-time">01:00 WEST</p>"#),
            "{html}"
        );
        assert!(html.contains(r#"id="outer-time">01:00 WEST</p>"#), "{html}");
        assert_eq!(hash, "election-hash");
        assert!(bytes.bytes_pdf.is_none());
        let data: Value = serde_json::from_slice(&bytes.bytes_json).unwrap();
        assert_eq!(data["reports"].as_array().unwrap().len(), 2);
        assert_eq!(data["reports"][0]["election_id"], "office");
    }

    #[test]
    fn reports_of_different_elections_render_the_event_zone_in_both_templates() {
        let (bytes, _) = renderer(true)
            .generate_report(
                vec![report("office"), report("another-office")],
                false,
                None,
                &HashMap::new(),
                true,
            )
            .unwrap();
        let html = String::from_utf8(bytes.bytes_html).unwrap();
        assert!(
            html.contains(r#"id="content-time">02:00 CEST</p>"#),
            "{html}"
        );
        assert!(html.contains(r#"id="outer-time">02:00 CEST</p>"#), "{html}");
        let data: Value = serde_json::from_slice(&bytes.bytes_json).unwrap();
        assert_eq!(data["reports"][0]["election_id"], "office");
        assert_eq!(data["reports"][1]["election_id"], "another-office");
    }

    #[test]
    fn older_report_inputs_without_timezones_render_utc_in_both_templates() {
        let (bytes, _) = renderer(false)
            .generate_report(vec![report("office")], false, None, &HashMap::new(), false)
            .unwrap();
        let html = String::from_utf8(bytes.bytes_html).unwrap();
        assert!(
            html.contains(r#"id="content-time">00:00 UTC</p>"#),
            "{html}"
        );
        assert!(html.contains(r#"id="outer-time">00:00 UTC</p>"#), "{html}");
    }
}

#[cfg(test)]
mod configuration_and_copies_tests {
    use super::*;
    use crate::cli::{state::Stage, CliRun};
    use crate::config::PipeConfig;
    use crate::pipes::pipe_name::PipeName;
    use sequent_core::election_config::manifest::{
        sha256_hex, ConfigurationStamp, ReportManifest, REPORT_MANIFEST_NAME,
    };
    use serde_json::json;
    use std::path::Path;

    const RESULTS_TEMPLATE: &str =
        include_str!("../../../../../.devcontainer/minio/public-assets/electoral_results_user.hbs");
    const INITIALIZATION_TEMPLATE: &str = include_str!(
        "../../../../../.devcontainer/minio/public-assets/initialization_report_user.hbs"
    );
    const BUILT_IN_TEMPLATE: &str = include_str!("../../resources/report_content.hbs");

    fn stamp() -> ConfigurationStamp {
        ConfigurationStamp {
            external_id: "ov-2028".into(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            template_sha256: "cd".repeat(32),
        }
    }

    fn stamp_line() -> String {
        format!(
            "Configuration revision 3, manifest SHA-256 {}",
            "ab".repeat(32)
        )
    }

    fn variables(stamped: bool) -> Map<String, Value> {
        let mut annotations = json!({
            "date_printed": "2028-04-09T00:00:00Z",
            "results_hash": "results",
            "app_hash": "hash",
            "app_version": "1.0",
            "software_version": "1.0",
            "executer_username": "admin",
        });
        if stamped {
            annotations["configuration_revision"] = json!("3");
            annotations["configuration_manifest_sha256"] = json!("ab".repeat(32));
        }
        let Value::Object(variables) = json!({
            "execution_annotations": annotations,
            "reports": [{
                "election_name": "Election",
                "contest": {
                    "name": "Contest",
                    "description": "",
                    "counting_algorithm": "other",
                    "min_votes": 0,
                    "max_votes": 1
                },
                "contest_result": {},
                "candidate_result": [],
            }]
        }) else {
            panic!("report variables must be an object");
        };
        variables
    }

    /// The template that included a report's content as a partial, before
    /// the content was rendered by itself.
    const REPORT_BASE: &str = "{{!--\n license header\n--}}\n\n{{> report_content }}\n";

    fn templates(content: &str) -> CompiledTemplates {
        CompiledTemplates::new([(REPORT_CONTENT, content)], &Map::new()).unwrap()
    }

    fn render(content: &str, copies: u32) -> String {
        render_copies(
            &templates(content),
            REPORT_CONTENT,
            &mut TemplateVariables::new(variables(true)),
            copies,
        )
        .unwrap()
    }

    fn pipe(config: PipeConfigGenerateReports, output_dir: PathBuf) -> GenerateReports {
        GenerateReports::new(PipeInputs {
            cli: CliRun {
                stage: "main".into(),
                pipe_id: "reports".into(),
                config: PathBuf::new(),
                input_dir: PathBuf::new(),
                output_dir,
            },
            root_path_config: PathBuf::new(),
            root_path_ballots: PathBuf::new(),
            root_path_tally_sheets: PathBuf::new(),
            root_path_database: PathBuf::new(),
            stage: Stage {
                name: "main".into(),
                current_pipe: Some(PipeName::GenerateReports),
                previous_pipe: None,
                pipeline: vec![PipeConfig {
                    id: "reports".into(),
                    pipe: PipeName::GenerateReports,
                    config: Some(serde_json::to_value(config).unwrap()),
                }],
            },
            election_list: vec![],
        })
    }

    fn config(
        copies: Option<u32>,
        configuration: Option<ConfigurationStamp>,
    ) -> PipeConfigGenerateReports {
        let mut execution_annotations = HashMap::from([(
            "date_printed".to_string(),
            "2028-04-09T00:00:00Z".to_string(),
        )]);
        if let Some(stamp) = &configuration {
            execution_annotations
                .insert("configuration_revision".into(), stamp.revision.to_string());
            execution_annotations.insert(
                "configuration_manifest_sha256".into(),
                stamp.manifest_sha256.clone(),
            );
        }
        PipeConfigGenerateReports {
            report_content_template: Some(RESULTS_TEMPLATE.to_string()),
            system_template: "<main>{{{rendered_user_template}}}</main>".into(),
            execution_annotations,
            copies,
            configuration,
            ..Default::default()
        }
    }

    #[test]
    fn the_results_templates_name_the_configuration_only_when_the_event_has_one() {
        for template in [BUILT_IN_TEMPLATE, RESULTS_TEMPLATE, INITIALIZATION_TEMPLATE] {
            let stamped = reports::render_template_text(template, variables(true)).unwrap();
            assert!(stamped.contains(&stamp_line()), "{stamped}");
            assert!(!stamped.contains("Copy "));

            let plain = reports::render_template_text(template, variables(false)).unwrap();
            assert!(!plain.contains("Configuration revision"), "{plain}");
            assert!(!plain.contains("manifest SHA-256"));
        }
    }

    #[test]
    fn a_report_printed_once_is_rendered_as_before() {
        for copies in [0, 1] {
            let rendered = render(RESULTS_TEMPLATE, copies);
            assert_eq!(
                rendered,
                reports::render_template(
                    "report_base",
                    HashMap::from([
                        ("report_base".to_string(), REPORT_BASE.to_string()),
                        (REPORT_CONTENT.to_string(), RESULTS_TEMPLATE.to_string()),
                    ]),
                    variables(true)
                )
                .unwrap()
            );
            assert!(!rendered.contains("report-copy"));
            assert!(!rendered.contains("Copy "));
        }
    }

    #[test]
    fn each_copy_follows_the_one_before_on_its_own_pages_and_numbers_itself() {
        for template in [BUILT_IN_TEMPLATE, RESULTS_TEMPLATE, INITIALIZATION_TEMPLATE] {
            let rendered = render(template, 3);
            assert_eq!(rendered.matches("<div class=\"report-copy\"").count(), 3);
            assert_eq!(rendered.matches("break-before: page").count(), 2);
            let positions: Vec<usize> = (1..=3)
                .map(|number| {
                    let label = format!("Copy {number} of 3");
                    assert_eq!(rendered.matches(&label).count(), 1, "{label}");
                    rendered.find(&label).unwrap()
                })
                .collect();
            assert!(positions[0] < positions[1] && positions[1] < positions[2]);
            assert_eq!(rendered.matches(&stamp_line()).count(), 3);
        }
    }

    #[test]
    fn a_template_that_cannot_be_drawn_fails_every_copy() {
        assert!(CompiledTemplates::new([(REPORT_CONTENT, "{{#if}}")], &Map::new()).is_err());
        let broken = templates("{{> missing }}");
        for copies in [1, 2] {
            let mut variables = TemplateVariables::new(variables(true));
            assert!(render_copies(&broken, REPORT_CONTENT, &mut variables, copies).is_err());
        }
    }

    #[test]
    fn the_copies_are_in_the_report_to_print_and_not_in_its_data() {
        let directory = PathBuf::new();
        let (once, _) = pipe(config(None, Some(stamp())), directory.clone())
            .generate_report(vec![], false, None, &HashMap::new(), false)
            .unwrap();
        let (copies, _) = pipe(config(Some(2), Some(stamp())), directory)
            .generate_report(vec![], false, None, &HashMap::new(), false)
            .unwrap();

        let html = String::from_utf8(copies.bytes_html).unwrap();
        assert!(
            html.starts_with("<main><div class=\"report-copy\">"),
            "{html}"
        );
        assert!(html.contains("Copy 1 of 2") && html.contains("Copy 2 of 2"));
        assert_eq!(html.matches(&stamp_line()).count(), 2);
        let single = String::from_utf8(once.bytes_html).unwrap();
        assert_eq!(single.matches(&stamp_line()).count(), 1);
        assert!(!single.contains("report-copy"));

        let data: Value = serde_json::from_slice(&copies.bytes_json).unwrap();
        assert_eq!(
            data,
            serde_json::from_slice::<Value>(&once.bytes_json).unwrap()
        );
        assert_eq!(data["execution_annotations"]["configuration_revision"], "3");
        assert!(data["execution_annotations"].get("copy_total").is_none());
    }

    /// Writes an election's report, or its consolidated one, without any
    /// contest.
    fn write_empty_report(
        config: PipeConfigGenerateReports,
        output_dir: &Path,
        election_id: &Uuid,
        is_consolidated: bool,
    ) {
        let pipe = pipe(config, output_dir.to_path_buf());
        pipe.write_report(
            &pipe.report_renderer().unwrap(),
            election_id,
            None,
            None,
            &[],
            false,
            None,
            false,
            false,
            None,
            &AreaNodes::new(),
            is_consolidated,
        )
        .unwrap();
    }

    #[test]
    fn a_report_of_a_signed_configuration_is_written_with_its_hash_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let election_id = Uuid::new_v4();
        let mut stamped = config(Some(2), Some(stamp()));
        stamped.tally_type = TallyType::ELECTORAL_RESULTS;
        write_empty_report(stamped, directory.path(), &election_id, false);

        let folder = PipeInputs::build_path(
            &directory
                .path()
                .join(PipeNameOutputDir::GenerateReports.as_ref()),
            &election_id,
            None,
            None,
        );
        let manifest: ReportManifest =
            serde_json::from_slice(&fs::read(folder.join(REPORT_MANIFEST_NAME)).unwrap()).unwrap();
        assert_eq!(manifest.report_type, "ELECTORAL_RESULTS");
        assert_eq!(manifest.configuration, stamp());
        let names: Vec<&str> = manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(names, vec![OUTPUT_HTML, OUTPUT_JSON]);
        for file in &manifest.files {
            let written = fs::read(folder.join(&file.path)).unwrap();
            assert_eq!(file.size, written.len() as u64);
            assert_eq!(file.sha256, sha256_hex(&written));
        }
    }

    #[test]
    fn a_report_of_any_other_event_is_written_without_a_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let election_id = Uuid::new_v4();
        write_empty_report(config(None, None), directory.path(), &election_id, true);
        let folder = PipeInputs::build_consolidated_report_path(
            &directory
                .path()
                .join(PipeNameOutputDir::GenerateReports.as_ref()),
            &election_id,
        );
        assert!(folder.join(OUTPUT_ALL_AREAS_HTML).is_file());
        assert!(!folder.join(REPORT_MANIFEST_NAME).exists());
    }
}

#[cfg(test)]
mod registry_registered_voters_tests {
    use super::*;

    fn registry_area(id: &str, value: Option<&str>) -> TreeNodeArea {
        TreeNodeArea {
            id: id.to_string(),
            tenant_id: String::new(),
            annotations: value.map(|v| serde_json::json!({ "miru:registered-voters": v })),
            election_event_id: String::new(),
            parent_id: None,
        }
    }

    #[test]
    fn registry_voters_area_report() {
        let a = registry_area("a", Some("14"));
        assert_eq!(sum_registry_registered_voters([&a].into_iter()), Some(14));
    }

    #[test]
    fn registry_voters_post_report_sums_areas() {
        let a = registry_area("a", Some("14"));
        let b = registry_area("b", Some("6"));
        assert_eq!(
            sum_registry_registered_voters([&a, &b].into_iter()),
            Some(20)
        );
    }

    #[test]
    fn registry_voters_missing_is_zero() {
        let a = registry_area("a", None);
        assert_eq!(
            sum_registry_registered_voters([&a].into_iter()).unwrap_or(0),
            0
        );
    }

    #[test]
    fn registry_voters_skips_malformed() {
        let a = registry_area("a", Some("14"));
        let b = registry_area("b", Some("abc"));
        assert_eq!(
            sum_registry_registered_voters([&a, &b].into_iter()),
            Some(14)
        );
    }
}

#[cfg(test)]
mod registry_covered_area_tests {
    use super::*;

    fn area(id: &str, voters: &str) -> TreeNodeArea {
        TreeNodeArea {
            id: id.to_string(),
            tenant_id: String::new(),
            annotations: Some(serde_json::json!({ "miru:registered-voters": voters })),
            election_event_id: String::new(),
            parent_id: None,
        }
    }

    fn event_areas() -> HashMap<String, TreeNodeArea> {
        // Event total: 12 + 14 + 10 + 14 = 50.
        [
            area("area-a", "12"),
            area("area-b", "14"),
            area("area-shared", "10"),
            area("area-other-election", "14"),
        ]
        .into_iter()
        .map(|area| (area.id.clone(), area))
        .collect()
    }

    fn sum(ids: &[String], areas_map: &HashMap<String, TreeNodeArea>) -> u64 {
        sum_registry_registered_voters(ids.iter().filter_map(|id| areas_map.get(id))).unwrap_or(0)
    }

    #[test]
    fn registry_covered_areas_post_without_contest_uses_its_own_areas() {
        let areas_map = event_areas();
        // Two Posts on different areas, both also on one shared area.
        let contests = vec![
            (
                "post-1".to_string(),
                vec!["area-a".to_string(), "area-shared".to_string()],
            ),
            (
                "post-2".to_string(),
                vec!["area-b".to_string(), "area-shared".to_string()],
            ),
        ];

        let ids = registry_covered_area_ids(None, None, Some(&contests), &areas_map);
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["area-a", "area-b", "area-shared"]);
        // 12 + 14 + 10, the shared area counted once; not the event's 50.
        assert_eq!(sum(&ids, &areas_map), 36);

        // A single Post only covers its own areas.
        let post_1 = registry_covered_area_ids(None, Some("post-1"), Some(&contests), &areas_map);
        assert_eq!(sum(&post_1, &areas_map), 22);

        // An area report is just that area.
        let one = registry_covered_area_ids(Some("area-b"), None, Some(&contests), &areas_map);
        assert_eq!(sum(&one, &areas_map), 14);

        // An unknown contest of a known election covers nothing (unchanged).
        let unknown = registry_covered_area_ids(None, Some("nope"), Some(&contests), &areas_map);
        assert!(unknown.is_empty());
    }

    #[test]
    fn registry_covered_areas_event_level_report_keeps_event_total() {
        let areas_map = event_areas();
        let ids = registry_covered_area_ids(None, None, None, &areas_map);
        assert_eq!(sum(&ids, &areas_map), 50);
        let ids = registry_covered_area_ids(None, Some("post-1"), None, &areas_map);
        assert_eq!(sum(&ids, &areas_map), 50);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod synthetic_tally_tests;

#[cfg(test)]
#[path = "results_reader_tests.rs"]
mod results_reader_tests;

#[cfg(test)]
#[path = "memory_tests.rs"]
mod memory_tests;
