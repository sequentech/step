// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The memory a report takes to render, and that rendering it without
//! copies writes the same bytes as before.

use super::results_reader_tests::allocations;
use super::synthetic_tally_tests::{manifest, manifest_digest, synthetic_tally, Shape};
use super::*;
use crate::cli::{state::Stage, CliRun};
use std::path::Path;

/// The user templates as they were: the content included as a partial by
/// one template for the HTML and one for the PDF.
const REFERENCE_BASE_HTML: &str = "{{!--\n license header\n--}}\n\n{{> report_content }}\n";
const REFERENCE_BASE_PDF: &str = "{{!--\n license header\n--}}\n\n{{> report_content }}";

/// A report's texts as the pipe rendered them before: the template data
/// serialized to a value, then to a second map for the templates, each
/// template render copying that map again (and the partial and its loop
/// copying it once more), and the PDF HTML rendered separately.
fn reference_render_text(
    pipe: &GenerateReports,
    renderer: &ReportRenderer,
    reports: &[ReportData],
    enable_pdfs: bool,
    election_hash: Option<String>,
    areas_map: &HashMap<String, TreeNodeArea>,
    is_consolidated: bool,
) -> (Vec<u8>, String, Option<String>, String) {
    let config = &renderer.config;
    let user_templates = CompiledTemplates::new(
        [
            ("report_base_html", REFERENCE_BASE_HTML),
            ("report_base_pdf", REFERENCE_BASE_PDF),
            (
                REPORT_CONTENT,
                config
                    .report_content_template
                    .as_deref()
                    .unwrap_or(include_str!("../../resources/report_content.hbs")),
            ),
        ],
        config.number_format_policy.unwrap_or_default(),
    )
    .unwrap();

    let mut execution_annotations = config.execution_annotations.clone();
    let computed_reports = pipe
        .compute_reports_in_order(
            reports,
            areas_map,
            is_consolidated,
            renderer.contest_order(reports),
        )
        .unwrap();
    let template_data = TemplateData {
        execution_annotations: execution_annotations.clone(),
        reports: computed_reports,
    };
    let json_data = serde_json::to_value(&template_data).unwrap();
    let bytes_json = json_data.to_string().as_bytes().to_vec();
    let results_hash = election_hash.unwrap_or_else(|| hash_b64(&bytes_json).unwrap());
    execution_annotations.insert("results_hash".to_string(), results_hash.clone());
    let template_data = TemplateData {
        execution_annotations,
        reports: template_data.reports,
    };
    let mut template_vars = template_data.to_map().unwrap();
    if let Some(policy) = config.number_format_policy {
        template_vars.insert(NUMBER_FORMAT_POLICY_VARIABLE.to_string(), json!(policy));
    }
    let render_system = |rendered_user_template: &str| {
        let mut variables = Map::new();
        variables.insert(
            "rendered_user_template".to_string(),
            serde_json::to_value(rendered_user_template).unwrap(),
        );
        renderer
            .system_template
            .render(
                SYSTEM_TEMPLATE,
                &ReportRenderer::system_variables(config, variables),
            )
            .unwrap()
    };
    let render_html_user = user_templates
        .render("report_base_html", &template_vars)
        .unwrap();
    let render_html = render_system(&render_html_user);
    let render_pdf = enable_pdfs.then(|| {
        let render_pdf_user = user_templates
            .render("report_base_pdf", &template_vars)
            .unwrap();
        let mut variables = Map::new();
        variables.insert(
            "rendered_user_template".to_string(),
            serde_json::to_value(&render_html_user).unwrap(),
        );
        let mut variables = ReportRenderer::system_variables(config, variables);
        variables.insert(
            "rendered_user_template".to_string(),
            serde_json::to_value(&render_pdf_user).unwrap(),
        );
        renderer
            .system_template
            .render(SYSTEM_TEMPLATE, &variables)
            .unwrap()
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

/// Every kind of report set the pipe renders: each contest's report with
/// its breakdowns, the election report, each area's report and the
/// consolidated report.
fn report_sets(pipe: &GenerateReports, renderer: &ReportRenderer) -> Vec<(Vec<ReportData>, bool)> {
    let election = &pipe.pipe_inputs.election_list[0];
    let areas_map = area_map(election);
    let mut sets = vec![];
    let mut contest_reports = vec![];
    for contest_input in &election.contest_list {
        let report = pipe
            .make_report(
                renderer,
                election,
                contest_input,
                None,
                false,
                None,
                &areas_map,
            )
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
            .make_area_reports(renderer, election, &area_contests, "hash", &areas_map, true)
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
    let tally = synthetic_tally(shape, config);
    let pipe = &tally.pipe;
    let renderer = pipe.report_renderer().unwrap();
    let areas_map = area_map(&pipe.pipe_inputs.election_list[0]);
    for (reports, is_consolidated) in report_sets(pipe, &renderer) {
        for election_hash in [None, Some("election hash".to_string())] {
            let rendered = pipe
                .render_report_text(
                    &renderer,
                    &reports,
                    true,
                    election_hash.clone(),
                    &areas_map,
                    is_consolidated,
                )
                .unwrap();
            let (json, html, pdf_html, results_hash) = reference_render_text(
                pipe,
                &renderer,
                &reports,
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
                    &renderer,
                    &reports,
                    false,
                    election_hash,
                    &areas_map,
                    is_consolidated,
                )
                .unwrap();
            assert_eq!(without_pdf.html, rendered.html);
            assert_eq!(without_pdf.pdf_html, None);
        }
    }
}

#[test]
fn reports_render_as_before() {
    assert_renders_as_before(json!({}));
}

#[test]
fn reports_render_as_before_with_a_number_format_and_several_annotations() {
    assert_renders_as_before(json!({
        "number_format_policy": "period-comma",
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

/// Whether serde_json keeps map keys in insertion order, as it does when a
/// crate in the build (windmill's dependencies do) enables its
/// `preserve_order` feature. Report JSON then lists keys in another order.
fn maps_preserve_order() -> bool {
    let mut map = Map::new();
    map.insert("b".to_string(), json!(1));
    map.insert("a".to_string(), json!(2));
    serde_json::to_string(&map).unwrap() == r#"{"b":1,"a":2}"#
}

/// Digests of every report the pipe wrote for a mid-sized election before
/// the reports were rendered without copies: with the default
/// configuration, and with a number format and several execution
/// annotations. With `preserve_order` the order of several annotations
/// changes between runs, so only the first digest is fixed.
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
                "1HyWjv8BLMwO7N+WMlM1qDG9fqq1bUD4ChNKCJD2ox503+rgLKa0KYq/ohPJU5a0EC3ZG3RZ6M0VlJp/tFL1ww"
            } else {
                "qiloRAjqVGorxVVvBM4F1OCwIZXPOTAno1efd6k2gWgu2VfvbIBguKHqvYQasQveffc2Mhc2b4K6QN4aa3I9Nw"
            }),
        ),
        (
            json!({
                "number_format_policy": "period-comma",
                "execution_annotations": {"date_printed": "x", "a": "1", "b": "2", "c": "3"},
            }),
            (!preserve_order).then_some(
                "dO9BcpkeFY/2x6zxI5X7CTbuF1W83WwSoYc5QLGGk8VYpiAAPRaGMN9Hn+y+UPLmrtR9AEEyV5T7WuyRPsEQ8g",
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

/// The most bytes rendering the election report of `contests` contests
/// holds at once, as before and now, and how many bytes its JSON has.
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
    let areas_map = area_map(election);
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
                &areas_map,
            )
        })
        .collect::<Result<Vec<ReportData>>>()
        .unwrap();
    let before = allocations::peak_bytes(THREADS, || {
        reference_render_text(pipe, &renderer, &reports, true, None, &areas_map, false);
    });
    let mut json_bytes = 0;
    let now = allocations::peak_bytes(THREADS, || {
        let rendered = pipe
            .render_report_text(&renderer, &reports, true, None, &areas_map, false)
            .unwrap();
        json_bytes = rendered.json.len();
    });
    (before, now, json_bytes)
}

/// The election report renders from one set of template variables: what it
/// holds at once is a small multiple of its own JSON, where it used to
/// hold more than thirty times as much.
#[test]
fn the_election_report_holds_its_variables_once() {
    let (before, now, json_bytes) = election_report_peaks(400);
    println!(
        "election report of 400 contests, {} KiB of JSON: peak {} KiB before ({:.1}x), {} KiB now ({:.1}x)",
        json_bytes / 1024,
        before / 1024,
        before as f64 / json_bytes as f64,
        now / 1024,
        now as f64 / json_bytes as f64
    );
    assert!(
        now < 12 * json_bytes,
        "peak {now} bytes for {json_bytes} bytes of JSON"
    );
    assert!(now * 3 < before, "peak {now} bytes, {before} before");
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

/// The subfolders of `dir` in the order the file system lists them.
fn listed_dirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect()
}

/// Every pipe starts by reading the config of every area-contest. The
/// folders are read in parallel and listed in the order the file system
/// lists them, as when they were read one at a time.
#[test]
fn pipe_inputs_list_contests_and_areas_in_folder_order() {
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
    let contest_dirs = listed_dirs(&election.path);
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
            listed_dirs(contest_dir)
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
