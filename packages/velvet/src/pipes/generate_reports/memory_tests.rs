// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The memory a report takes to render, and that it has the same bytes as one
//! rendered from a copy of its data.

use super::results_reader_tests::allocations;
use super::synthetic_tally_tests::{
    event_config, event_shapes, manifest, manifest_digest, maps_preserve_order, synthetic_event,
    synthetic_tally, Shape, EVENT_CONTENT_TEMPLATE, EVENT_SYSTEM_TEMPLATE,
};
use super::*;
use crate::cli::{state::Stage, CliRun};
use serde_json::json;
use std::path::Path;

/// The user templates of the reference: the content included as a partial by
/// one template for the HTML and one for the PDF.
const REFERENCE_BASE_HTML: &str = "{{!--\n license header\n--}}\n\n{{> report_content }}\n";
const REFERENCE_BASE_PDF: &str = "{{!--\n license header\n--}}\n\n{{> report_content }}";

/// The registered voters of a report as they were added up before: from a
/// list of every contest and area of the election, made for each report.
fn reference_registered_voters(
    pipe: &GenerateReports,
    report: &ReportData,
    areas_map: &HashMap<String, TreeNodeArea>,
) -> String {
    let election_contests: Option<Vec<(String, Vec<String>)>> = pipe
        .pipe_inputs
        .election_list
        .iter()
        .find(|election| election.id.to_string() == report.election_id)
        .map(|election| {
            election
                .contest_list
                .iter()
                .map(|contest| {
                    (
                        contest.id.to_string(),
                        contest
                            .area_list
                            .iter()
                            .map(|area| area.id.to_string())
                            .collect(),
                    )
                })
                .collect()
        });
    let covered_area_ids = registry_covered_area_ids(
        report.area.as_ref().map(|area| area.id.as_str()),
        report.contest.as_ref().map(|contest| contest.id.as_str()),
        election_contests.as_deref(),
        areas_map,
    );
    sum_registry_registered_voters(covered_area_ids.iter().filter_map(|id| areas_map.get(id)))
        .unwrap_or(0)
        .to_string()
}

/// A report's copies as they were rendered before, each from its own copy
/// of the variables and with its templates compiled again.
fn reference_render_copies(
    template_name: &str,
    template_map: &HashMap<String, String>,
    template_vars: &Map<String, Value>,
    copies: u32,
) -> String {
    let render = |variables: Map<String, Value>| {
        reports::render_template(template_name, template_map.clone(), variables).unwrap()
    };
    if copies <= 1 {
        return render(template_vars.clone());
    }
    (1..=copies)
        .map(|number| {
            let mut variables = template_vars.clone();
            let annotations = variables["execution_annotations"].as_object_mut().unwrap();
            annotations.insert("copy_number".into(), json!(number.to_string()));
            annotations.insert("copy_total".into(), json!(copies.to_string()));
            let page_break = if number == 1 {
                ""
            } else {
                " style=\"break-before: page; page-break-before: always;\""
            };
            format!(
                "<div class=\"report-copy\"{page_break}>\n{}\n</div>\n",
                render(variables)
            )
        })
        .collect()
}

/// A report's texts as the pipe rendered them before: the template data
/// serialized to a value, then to a second map for the templates, each
/// template render copying that map again (and the partial and its loop
/// copying it once more), and the PDF HTML rendered separately.
///
/// `execution_annotations` are the pipe's as the renderer read them: the same
/// annotations read again from the config can come out in another order.
fn reference_render_text(
    pipe: &GenerateReports,
    mut execution_annotations: HashMap<String, String>,
    reports: &[ReportData],
    enable_pdfs: bool,
    election_hash: Option<String>,
    areas_map: &HashMap<String, TreeNodeArea>,
    is_consolidated: bool,
) -> (Vec<u8>, String, Option<String>, String) {
    let config = pipe.get_config().unwrap();
    let computed_reports = pipe
        .compute_reports(reports.to_vec(), areas_map, is_consolidated)
        .unwrap();
    let template_data = TemplateData {
        execution_annotations: execution_annotations.clone(),
        reports: computed_reports.clone(),
    };
    let json_data = serde_json::to_value(template_data).unwrap();
    let bytes_json = json_data.to_string().as_bytes().to_vec();
    let results_hash = election_hash.unwrap_or_else(|| hash_b64(&bytes_json).unwrap());
    execution_annotations.insert("results_hash".to_string(), results_hash.clone());
    let template_data = TemplateData {
        execution_annotations,
        reports: computed_reports,
    };
    let mut template_vars = template_data.clone().to_map().unwrap();
    add_template_time_variables(
        &mut template_vars,
        &config.template_variables,
        &config.election_time_zones,
        reports
            .first()
            .filter(|first| {
                reports
                    .iter()
                    .all(|report| report.election_id == first.election_id)
            })
            .map(|report| report.election_id.as_str()),
    );

    let report_content = config
        .report_content_template
        .unwrap_or(include_str!("../../resources/report_content.hbs").to_string());
    let template_map = HashMap::from([
        (
            "report_base_html".to_string(),
            REFERENCE_BASE_HTML.to_string(),
        ),
        (
            "report_base_pdf".to_string(),
            REFERENCE_BASE_PDF.to_string(),
        ),
        (REPORT_CONTENT.to_string(), report_content),
    ]);
    let copies = config.copies.unwrap_or(1);
    let render_html_user =
        reference_render_copies("report_base_html", &template_map, &template_vars, copies);

    let mut system_vars = Map::new();
    system_vars.insert(
        "rendered_user_template".to_string(),
        json!(render_html_user),
    );
    if let Value::Object(extra_data) = &config.extra_data {
        system_vars.extend(extra_data.clone());
    }
    for key in ["electionEventTimezone", "electionTimezone", "timezoneTexts"] {
        if let Some(value) = template_vars.get(key) {
            system_vars.insert(key.to_string(), value.clone());
        }
    }
    let render_html =
        reports::render_template_text(&config.system_template, system_vars.clone()).unwrap();
    let render_pdf = enable_pdfs.then(|| {
        let render_pdf_user =
            reference_render_copies("report_base_pdf", &template_map, &template_vars, copies);
        system_vars.insert("rendered_user_template".to_string(), json!(render_pdf_user));
        reports::render_template_text(&config.system_template, system_vars).unwrap()
    });
    (bytes_json, render_html, render_pdf, results_hash)
}

fn area_map(election: &InputElectionConfig) -> HashMap<String, TreeNodeArea> {
    election
        .areas
        .iter()
        .map(|area| (area.id.clone(), area.clone()))
        .collect()
}

/// Every kind of report set the pipe renders for an election: each contest's
/// report with its breakdowns, the election report, each area's report and
/// the consolidated report.
fn report_sets(
    pipe: &GenerateReports,
    renderer: &ReportRenderer<'_>,
    election: &InputElectionConfig,
) -> Vec<(Vec<ReportData>, bool)> {
    let areas = area_nodes(&election.areas);
    let mut sets = vec![];
    let mut contest_reports = vec![];
    for contest_input in &election.contest_list {
        let report = pipe
            .make_report(renderer, election, contest_input, None, false, None, &areas)
            .unwrap();
        let breakdowns = pipe
            .read_breakdowns(
                &election.id,
                &election.name,
                &election.alias,
                &election.description,
                &election.dates,
                &election.annotations,
                &election.election_event_annotations,
                Some(&contest_input.id),
                &contest_input.contest,
                None,
                &None,
                false,
                None,
            )
            .unwrap();
        let mut combined = vec![report.clone()];
        combined.extend(breakdowns);
        sets.push((combined, false));
        contest_reports.push(report);
    }
    let mut election_report = contest_reports.clone();
    election_report.push(ReportData {
        contest: None,
        contest_result: None,
        winners: vec![],
        election_results: Some(ElectionResultReport {
            census: 5000,
            percentage_census: 100.0,
            total_votes: 20,
            percentage_total_votes: 0.4,
            total_blank_ballots: Some(3),
            percentage_total_blank_ballots: Some(15.0),
            ..Default::default()
        }),
        ..contest_reports[0].clone()
    });
    sets.push((election_report, false));

    let mut consolidated = vec![];
    for area_contests in group_contests_by_area(election) {
        let area_reports = pipe
            .make_area_reports(renderer, election, &area_contests, "hash", &areas, true)
            .unwrap();
        sets.push((area_reports.clone(), false));
        consolidated.extend(area_reports);
    }
    consolidated.extend(contest_reports);
    sets.push((consolidated, true));
    sets
}

fn assert_renders_as_before(config: serde_json::Value) {
    let shape = Shape {
        contests: 7,
        areas: 6,
        areas_per_contest: 3,
        extras: true,
    };
    let event = synthetic_event(&[shape], config);
    assert_event_renders_as_before(&event.pipe);
}

fn assert_event_renders_as_before(pipe: &GenerateReports) {
    let renderer = pipe.report_renderer().unwrap();
    // The elections' reports together, as a report about several of them.
    let mut event_reports = vec![];
    for election in &pipe.pipe_inputs.election_list {
        let sets = report_sets(pipe, &renderer, election);
        event_reports.extend(sets.iter().flat_map(|(reports, _)| reports).cloned());
        for (reports, is_consolidated) in sets {
            assert_reports_render_as_before(pipe, &renderer, election, &reports, is_consolidated);
        }
    }
    let first_election = &pipe.pipe_inputs.election_list[0];
    assert_reports_render_as_before(pipe, &renderer, first_election, &event_reports, false);
    assert_reports_render_as_before(pipe, &renderer, first_election, &[], false);
}

fn assert_reports_render_as_before(
    pipe: &GenerateReports,
    renderer: &ReportRenderer<'_>,
    election: &InputElectionConfig,
    reports: &[ReportData],
    is_consolidated: bool,
) {
    let (areas, areas_map) = (area_nodes(&election.areas), area_map(election));
    for election_hash in [None, Some("election hash".to_string())] {
        let rendered = pipe
            .render_report_text(
                renderer,
                reports,
                true,
                election_hash.clone(),
                &areas,
                is_consolidated,
            )
            .unwrap();
        let (json, html, pdf_html, results_hash) = reference_render_text(
            pipe,
            renderer.config.execution_annotations.clone(),
            reports,
            true,
            election_hash.clone(),
            &areas_map,
            is_consolidated,
        );
        assert_eq!(
            String::from_utf8(rendered.json).unwrap(),
            String::from_utf8(json).unwrap()
        );
        assert_eq!(rendered.html, html);
        assert_eq!(rendered.pdf_html, pdf_html);
        assert_eq!(rendered.results_hash, results_hash);

        let without_pdf = pipe
            .render_report_text(
                renderer,
                reports,
                false,
                election_hash,
                &areas,
                is_consolidated,
            )
            .unwrap();
        assert_eq!(without_pdf.html, rendered.html);
        assert_eq!(without_pdf.pdf_html, None);
    }
}

#[test]
fn reports_render_as_before() {
    assert_renders_as_before(json!({}));
}

#[test]
fn reports_render_as_before_with_several_annotations() {
    assert_renders_as_before(json!({
        "execution_annotations": {
            "date_printed": "2026-01-01 00:00",
            "a": "1",
            "b": "2",
            "c": "3",
        },
    }));
}

#[test]
fn reports_render_as_before_with_a_custom_content_template() {
    for template in [
        "plain",
        "  {{#each reports as |report|}}\n  {{report.contest.name}}\n  {{/each}}\n",
        "\n\n  x\n    {{#if reports}}\n  y {{ execution_annotations.results_hash }}\n {{/if}}  \n",
        "{{#*inline \"p\"}}\n  in {{this.election_name}}\n{{/inline}}\n  {{#each reports}}{{> p}}{{/each}}\n",
        "{{reports.0.election_name}}\n{{#each reports}}\n\t{{format_u64 this.contest_result.census}}\n{{/each}}",
    ] {
        assert_renders_as_before(json!({ "report_content_template": template }));
    }
}

/// Extra data that names the rendered user template overrides it in the
/// HTML, but not in the PDF.
#[test]
fn reports_render_as_before_with_extra_data_naming_the_user_template() {
    assert_renders_as_before(json!({
        "extra_data": {
            "file_qrcode_lib": "https://assets.example/qrcode.js",
            "rendered_user_template": "from extra data",
        },
    }));
}

/// Elections with a zone each, their texts and several copies: with
/// templates that print every variable a report is given.
#[test]
fn reports_render_as_before_with_zones_and_copies() {
    for copies in [json!(null), json!(0), json!(1), json!(3)] {
        let mut config = event_config();
        config["copies"] = copies;
        assert_event_renders_as_before(&synthetic_event(&event_shapes(), config).pipe);
    }
}

/// The report's own data wins over the run's variables, and the zone of an
/// election over the one in the pipe's extra data, which the outer template
/// uses when the run has none.
#[test]
fn reports_render_as_before_when_variables_share_a_name() {
    let templates = json!({
        "report_content_template": EVENT_CONTENT_TEMPLATE,
        "system_template": EVENT_SYSTEM_TEMPLATE,
        "extra_data": {
            "electionTimezone": "America/Bogota",
            "copy": "extra",
        },
    });
    let run_variables = json!({
        "reports": "from the run",
        "execution_annotations": "from the run",
        "copy": "run",
        "electionEventTimezone": "Europe/Madrid",
    });
    for template_variables in [json!({}), run_variables] {
        let mut config = templates.clone();
        config["template_variables"] = template_variables;
        assert_renders_as_before(config);
    }
}

/// The registered voters of every report, of the election's own and of an
/// event-level report, are those added up from the list of every contest and
/// area.
#[test]
fn registered_voters_are_the_ones_added_up_before() {
    let shape = Shape {
        contests: 7,
        areas: 9,
        areas_per_contest: 4,
        extras: true,
    };
    let mut event = synthetic_event(&[shape, shape], json!({}));
    for election in &mut event.pipe.pipe_inputs.election_list {
        for (index, area) in election.areas.iter_mut().enumerate() {
            area.annotations = match index {
                0 => None,
                1 => Some(json!({ MIRU_AREA_REGISTERED_VOTERS_KEY: "not a number" })),
                2 => Some(json!({ MIRU_AREA_REGISTERED_VOTERS_KEY: 1000 })),
                _ => Some(json!({
                    MIRU_AREA_REGISTERED_VOTERS_KEY: (1u64 << index).to_string(),
                })),
            };
        }
    }
    let pipe = &event.pipe;
    let renderer = pipe.report_renderer().unwrap();
    let mut figures = std::collections::BTreeSet::new();
    for election in &pipe.pipe_inputs.election_list {
        let areas_map = area_map(election);
        let mut reports: Vec<ReportData> = report_sets(pipe, &renderer, election)
            .into_iter()
            .flat_map(|(reports, _)| reports)
            .collect();
        // The same reports in an election that the run doesn't have.
        reports.extend(reports.clone().into_iter().map(|report| ReportData {
            election_id: Uuid::nil().to_string(),
            ..report
        }));
        for report in reports {
            let expected = reference_registered_voters(pipe, &report, &areas_map);
            let computed = pipe
                .compute_reports(vec![report], &areas_map, false)
                .unwrap();
            assert_eq!(computed[0].area_annotations["registered_voters"], expected);
            figures.insert(expected);
        }
    }
    // One figure per area, contest and election, and that of every area.
    assert!(figures.len() > 9, "{figures:?}");
}

/// Digests of every report the pipe wrote for a mid-sized election before
/// the reports were rendered without copies: with the default
/// configuration, and with several execution annotations. With
/// `preserve_order` the order of several annotations changes between runs, so
/// only the first digest is fixed.
#[test]
fn report_trees_are_byte_identical_to_the_reference() {
    let shape = Shape {
        contests: 40,
        areas: 30,
        areas_per_contest: 4,
        extras: true,
    };
    let preserve_order = maps_preserve_order();
    let cases = [
        (
            json!({}),
            Some(if preserve_order {
                "W+JISlBY2pi407L5lUDYKV5EEfozSWMEn0N2uxU9ATAVCi5RknthBbJy1pmd38RK7gbogp/yb/enCMEmgGpK9Q"
            } else {
                "lWvVVWvrPs8/8uSncWXGYhzk/q3qwGIkqPkD3LHGeejRGmoSHJ1uw8Ud/CLV0k/sbvqQjVWb7cePUXhRlaBmew"
            }),
        ),
        (
            json!({
                "execution_annotations": {"date_printed": "x", "a": "1", "b": "2", "c": "3"},
            }),
            (!preserve_order).then_some(
                "1h9+lj83Qh++sq6O8JNQ00navL2r9QQdv9EsGixjYjTVwUIlqxARdzN9I9sN3DNG5Z48TLgjI/jFfRoqReAT1w",
            ),
        ),
    ];
    for (config, expected) in cases {
        let Some(expected) = expected else {
            continue;
        };
        let tally = synthetic_tally(shape, config);
        tally.pipe.exec().unwrap();
        let files = manifest(&tally.reports_dir());
        assert_eq!(
            (files.len(), manifest_digest(&files).as_str()),
            (480, expected)
        );
    }
}

const THREADS: usize = 2;

/// The most bytes rendering the election report of `contests` contests holds
/// at once, by the reference and by the pipe, and how many bytes its JSON has.
fn election_report_peaks(contests: u128) -> (usize, usize, usize) {
    let shape = Shape {
        contests,
        areas: 50,
        areas_per_contest: 3,
        extras: false,
    };
    let tally = synthetic_tally(shape, json!({}));
    let pipe = &tally.pipe;
    let election = &pipe.pipe_inputs.election_list[0];
    let renderer = pipe.report_renderer().unwrap();
    let (areas, areas_map) = (area_nodes(&election.areas), area_map(election));
    let reports = election
        .contest_list
        .iter()
        .map(|contest_input| {
            pipe.make_report(
                &renderer,
                election,
                contest_input,
                None,
                false,
                None,
                &areas,
            )
        })
        .collect::<Result<Vec<ReportData>>>()
        .unwrap();
    let reference = allocations::peak_bytes(THREADS, || {
        let annotations = renderer.config.execution_annotations.clone();
        reference_render_text(pipe, annotations, &reports, true, None, &areas_map, false);
    });
    let mut json_bytes = 0;
    let peak = allocations::peak_bytes(THREADS, || {
        let rendered = pipe
            .render_report_text(&renderer, &reports, true, None, &areas, false)
            .unwrap();
        json_bytes = rendered.json.len();
    });
    (reference, peak, json_bytes)
}

/// The election report renders from one set of template variables: what it
/// holds at once is a small multiple of its own JSON, not the thirty times as
/// much that the reference's copies take.
#[test]
fn the_election_report_holds_its_variables_once() {
    let (reference, peak, json_bytes) = election_report_peaks(400);
    println!(
        "election report of 400 contests, {} KiB of JSON: peak {} KiB ({:.1}x), {} KiB in the reference ({:.1}x)",
        json_bytes / 1024,
        peak / 1024,
        peak as f64 / json_bytes as f64,
        reference / 1024,
        reference as f64 / json_bytes as f64
    );
    assert!(
        peak < 12 * json_bytes,
        "peak {peak} bytes for {json_bytes} bytes of JSON"
    );
    assert!(
        peak * 3 < reference,
        "peak {peak} bytes, {reference} in the reference"
    );
}

/// The most bytes the pipe holds at once, without the consolidated report
/// (which holds every report of the election by design).
fn pipe_peak(shape: Shape, policy: &str) -> usize {
    let mut tally = synthetic_tally(shape, json!({ "tally_reports_policy": policy }));
    tally.pipe.pipe_inputs.election_list[0].presentation = None;
    let pipe = &tally.pipe;
    allocations::peak_bytes(THREADS, || pipe.exec().unwrap())
}

/// With the contests fixed, adding areas and area-contests adds little to
/// what the pipe holds at once: the election report over every contest is
/// the largest thing it renders, and each area's reports are dropped once
/// written.
#[test]
fn the_pipe_peak_does_not_grow_with_the_areas() {
    let contests = 120;
    let small = pipe_peak(
        Shape {
            contests,
            areas: 100,
            areas_per_contest: 3,
            extras: false,
        },
        "all",
    );
    let large = pipe_peak(
        Shape {
            contests,
            areas: 1200,
            areas_per_contest: 30,
            extras: false,
        },
        "all",
    );
    let area_contests = (contests * 30 - contests * 3) as usize;
    let per_area_contest = large.saturating_sub(small) / area_contests;
    println!(
        "pipe peak: {} KiB with {} area-contests, {} KiB with {} ({per_area_contest} bytes per added area-contest)",
        small / 1024,
        contests * 3,
        large / 1024,
        contests * 30
    );
    assert!(
        per_area_contest < 1024,
        "{per_area_contest} bytes per area-contest"
    );
}

/// What the pipe holds at once and how long it takes for elections of
/// several shapes, the last one about the size of an event with five
/// thousand areas. Run by hand: it takes a few minutes in a debug build.
#[test]
#[ignore]
fn measure_pipe_peaks() {
    for (contests, areas, areas_per_contest) in [
        (500, 500, 3),
        (2000, 500, 3),
        (500, 2000, 12),
        (3400, 5200, 5),
    ] {
        let shape = Shape {
            contests,
            areas,
            areas_per_contest,
            extras: false,
        };
        let mut tally = synthetic_tally(shape, json!({}));
        tally.pipe.pipe_inputs.election_list[0].presentation = None;
        let pipe = &tally.pipe;
        let started = std::time::Instant::now();
        let peak = allocations::peak_bytes(8, || pipe.exec().unwrap());
        println!(
            "{contests} contests, {areas} areas, {} area-contests: peak {} MiB in {:?}",
            contests * areas_per_contest,
            peak >> 20,
            started.elapsed()
        );
    }
}

/// Writes the config folders of an election with `contests` contests, each
/// in `areas_per_contest` of `areas` areas.
fn write_configs(root: &Path, contests: u128, areas: u128, areas_per_contest: u128) {
    use crate::fixtures::contests::get_contest_1;
    use crate::pipes::pipe_inputs::{
        ElectionConfig, AREA_CONFIG_FILE, CONTEST_CONFIG_FILE, DEFAULT_DIR_CONFIGS,
        ELECTION_CONFIG_FILE, PREFIX_AREA, PREFIX_CONTEST, PREFIX_ELECTION,
    };
    let election_id = Uuid::from_u128(1);
    let area_id = |index: u128| Uuid::from_u128((1 << 64) | index);
    let election_dir = root
        .join(DEFAULT_DIR_CONFIGS)
        .join(format!("{PREFIX_ELECTION}{election_id}"));
    fs::create_dir_all(&election_dir).unwrap();
    let config = ElectionConfig {
        id: election_id,
        name: "Election".to_string(),
        alias: "Election".to_string(),
        description: String::new(),
        annotations: HashMap::new(),
        election_event_annotations: HashMap::new(),
        tenant_id: Uuid::nil(),
        election_event_id: Uuid::nil(),
        census: 0,
        total_votes: 0,
        ballot_styles: Default::default(),
        areas: (0..areas)
            .map(|index| TreeNodeArea {
                id: area_id(index).to_string(),
                tenant_id: Uuid::nil().to_string(),
                annotations: None,
                election_event_id: Uuid::nil().to_string(),
                parent_id: None,
            })
            .collect(),
        dates: None,
        presentation: None,
    };
    fs::write(
        election_dir.join(ELECTION_CONFIG_FILE),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    for contest_index in 0..contests {
        let contest_id = Uuid::from_u128((2 << 64) | contest_index);
        let contest_dir = election_dir.join(format!("{PREFIX_CONTEST}{contest_id}"));
        fs::create_dir_all(&contest_dir).unwrap();
        let mut contest = get_contest_1(&Uuid::nil(), &Uuid::nil(), &election_id);
        contest.id = contest_id.to_string();
        fs::write(
            contest_dir.join(CONTEST_CONFIG_FILE),
            serde_json::to_vec(&contest).unwrap(),
        )
        .unwrap();
        for offset in 0..areas_per_contest {
            let index = (contest_index * 3 + offset) % areas;
            let area = AreaConfig {
                id: area_id(index),
                name: format!("Area {index:05}"),
                tenant_id: Uuid::nil(),
                election_event_id: Uuid::nil(),
                election_id,
                census: 10,
                parent_id: None,
                auditable_votes: 0,
                votes_by_channel: None,
            };
            let area_dir = contest_dir.join(format!("{PREFIX_AREA}{}", area.id));
            fs::create_dir_all(&area_dir).unwrap();
            fs::write(
                area_dir.join(AREA_CONFIG_FILE),
                serde_json::to_vec(&area).unwrap(),
            )
            .unwrap();
        }
    }
}

/// The subfolders of `dir`, by name.
fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// Every pipe starts by reading the config of every area-contest. The
/// folders are read in parallel and stay in the order of their names.
#[test]
fn pipe_inputs_list_contests_and_areas_by_folder_name() {
    let dir = tempfile::tempdir().unwrap();
    write_configs(dir.path(), 60, 40, 6);
    let cli = CliRun {
        stage: "main".to_string(),
        pipe_id: "gen-report".to_string(),
        config: PathBuf::new(),
        input_dir: dir.path().to_path_buf(),
        output_dir: dir.path().join("output"),
    };
    let stage = Stage {
        name: "main".to_string(),
        pipeline: vec![],
        current_pipe: None,
        previous_pipe: None,
    };
    let mut inputs = None;
    let started = std::time::Instant::now();
    let peak = allocations::peak_bytes(4, || {
        inputs = Some(PipeInputs::new(cli, stage).unwrap());
    });
    println!(
        "read 360 area-contest configs in {:?}, peak {} KiB",
        started.elapsed(),
        peak / 1024
    );
    let inputs = inputs.unwrap();

    let election = &inputs.election_list[0];
    let contest_dirs = sorted_dirs(&election.path);
    assert_eq!(
        election
            .contest_list
            .iter()
            .map(|contest| contest.path.clone())
            .collect::<Vec<_>>(),
        contest_dirs
    );
    for (contest, contest_dir) in election.contest_list.iter().zip(&contest_dirs) {
        assert_eq!(contest.contest.id, contest.id.to_string());
        assert_eq!(
            contest
                .area_list
                .iter()
                .map(|area| area.path.clone())
                .collect::<Vec<_>>(),
            sorted_dirs(contest_dir)
        );
        for area in &contest.area_list {
            assert_eq!(area.area.id, area.id);
            assert_eq!(area.contest_id, contest.id);
        }
    }
    assert_eq!(
        election
            .contest_list
            .iter()
            .map(|contest| contest.area_list.len())
            .sum::<usize>(),
        360
    );
}
