// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The COMELEC ballot images template (sequentech/meta#15621) over the data
//! the platform really sends: synthetic multi-contest ballots through the
//! pipe's own render path, with the platform's system template.

use super::*;
use sequent_core::ballot::{CandidatePresentation, CandidateUrl};
use sequent_core::ballot_codec::multi_ballot::{DecodedContestChoice, DecodedContestChoices};
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use serde_json::json;
use uuid::Uuid;

const COMELEC_TEMPLATE: &str =
    include_str!("../../templates/ballot_images/comelec_ballot_images.hbs");
const SYSTEM_TEMPLATE: &str = include_str!("../../src/resources/ballot_images_system.hbs");
/// The workbook cell's PDF options: one 9.375 x 15.625 inch sheet per page.
const PDF_OPTIONS: &str = r#"{"landscape":false,"margin_bottom":0,"margin_left":0,"margin_right":0,"margin_top":0,"paper_height":15.625,"paper_width":9.375,"prefer_css_page_size":true,"print_background":true,"scale":1}"#;
const BUCKET: &str = "http://bucket.invalid/public";

const SURNAMES: [&str; 10] = [
    "DELA CRUZ",
    "SANTOS",
    "REYES",
    "GARCIA",
    "MENDOZA",
    "BAUTISTA",
    "AQUINO",
    "RAMOS",
    "VILLANUEVA",
    "NAVARRO",
];
const GIVEN: [&str; 5] = ["JUAN", "MARIA", "JOSE", "ANA", "PEDRO"];

fn photo(id: &str) -> Option<Vec<CandidateUrl>> {
    Some(vec![CandidateUrl {
        url: format!("tenant-t/document-{id}/{id}.svg"),
        kind: None,
        title: None,
        is_image: true,
    }])
}

/// `count` synthetic candidates in custom order; `photos` gives each a
/// public bucket portrait the way an imported workbook does.
fn candidates(prefix: &str, count: usize, photos: bool) -> Vec<Candidate> {
    (0..count)
        .map(|i| {
            let id = format!("{prefix}-{i:02}");
            let name = if photos {
                format!("{}, {}", SURNAMES[i % 10], GIVEN[(i / 10) % 5])
            } else {
                format!("SAMPLE PARTY {}", i + 1)
            };
            Candidate {
                id: id.clone(),
                name: Some(name),
                presentation: Some(CandidatePresentation {
                    sort_order: Some(i as i64),
                    urls: if photos { photo(&id) } else { None },
                    ..CandidatePresentation::new()
                }),
                ..Default::default()
            }
        })
        .collect()
}

fn comelec_contest(n: u128, name: &str, max_votes: i64, candidates: Vec<Candidate>) -> Contest {
    let mut contest = Contest {
        id: Uuid::from_u128(n).to_string(),
        name: Some(name.into()),
        max_votes,
        candidates,
        ..Default::default()
    };
    let mut presentation = contest.presentation.clone().unwrap_or_default();
    presentation.candidates_order = Some(CandidatesOrder::Custom);
    contest.presentation = Some(presentation);
    contest
}

/// Not in ballot order on purpose: the template puts PRESIDENT first.
pub(super) fn comelec_contests() -> Vec<Contest> {
    vec![
        comelec_contest(11, "SENATOR", 12, candidates("sen", 50, true)),
        comelec_contest(12, "PARTY LIST", 1, candidates("pl", 60, false)),
        comelec_contest(10, "PRESIDENT", 1, candidates("pres", 2, true)),
    ]
}

pub(super) fn comelec_election(contests: &[Contest]) -> InputElectionConfig {
    let mut election = InputElectionConfig {
        id: Uuid::from_u128(2),
        name: "Bangkok PCG".into(),
        alias: "May 12, 2025 National and Local Elections".into(),
        description: String::new(),
        dates: None,
        annotations: HashMap::from([
            ("clustered_precint_id".into(), "0001A".into()),
            ("miru:precinct-code".into(), "APTH0001".into()),
        ]),
        election_event_annotations: HashMap::new(),
        ballot_styles: Default::default(),
        contest_list: vec![],
        path: PathBuf::new(),
        census: 10,
        total_votes: 2,
        areas: vec![],
        presentation: None,
    };
    election.contest_list = contests
        .iter()
        .map(|contest| crate::pipes::pipe_inputs::InputContestConfig {
            id: Uuid::parse_str(&contest.id).unwrap(),
            election_id: election.id,
            contest: contest.clone(),
            area_list: vec![],
            path: PathBuf::new(),
        })
        .collect();
    election
}

pub(super) fn comelec_ballot(
    serial: &str,
    marks: &[(&Contest, Vec<String>)],
) -> DecodedBallotChoices {
    DecodedBallotChoices {
        is_explicit_invalid: false,
        is_blank_ballot: false,
        serial_number: Some(serial.into()),
        choices: marks
            .iter()
            .map(|(contest, ids)| DecodedContestChoices {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                choices: ids.iter().cloned().map(DecodedContestChoice).collect(),
                invalid_errors: vec![],
                invalid_alerts: vec![],
            })
            .collect(),
    }
}

/// One fully marked ballot (1 president, 12 senators, 1 party) and one blank.
pub(super) fn comelec_ballots(contests: &[Contest]) -> Vec<DecodedBallotChoices> {
    let (senate, party, president) = (&contests[0], &contests[1], &contests[2]);
    let marked = comelec_ballot(
        "BANGKOK-PCG-SAMPLE-0001",
        &[
            (senate, (0..12).map(|i| format!("sen-{i:02}")).collect()),
            (party, vec!["pl-00".into()]),
            (president, vec!["pres-00".into()]),
        ],
    );
    let blank = comelec_ballot(
        "BANGKOK-PCG-SAMPLE-0002",
        &[(senate, vec![]), (party, vec![]), (president, vec![])],
    );
    vec![marked, blank]
}

fn comelec_config(bucket: &str, enable_pdfs: bool) -> PipeConfigBallotImages {
    let mut config = PipeConfigBallotImages::mcballot();
    config.enable_pdfs = enable_pdfs;
    config.template = COMELEC_TEMPLATE.into();
    config.system_template = SYSTEM_TEMPLATE.into();
    config.pdf_options = Some(serde_json::from_str::<PrintToPdfOptionsLocal>(PDF_OPTIONS).unwrap());
    // What build_ballot_images_pipe_config sends.
    config.extra_data = json!({
        "title": "SAMPLE • COMELEC TEST EVENT DATA • NOT FOR VOTING",
        "file_logo": format!("{bucket}/public-assets/sequent-logo.svg"),
        "file_qrcode_lib": format!("{bucket}/public-assets/qrcode.min.js"),
        "public_bucket_url": format!("{bucket}/"),
    });
    config.execution_annotations = Some(HashMap::from([(
        "app_version".to_string(),
        "0.0.0-synthetic".to_string(),
    )]));
    config
}

fn render(bucket: &str, enable_pdfs: bool) -> (Option<Vec<u8>>, String) {
    let contests = comelec_contests();
    let election = comelec_election(&contests);
    let ballots = convert_ballots(&election, comelec_ballots(&contests)).unwrap();
    let (pdf, html) = MCBallotImages::new(image_pipe_inputs())
        .print_ballot_images(
            &ballots,
            &contests,
            &election,
            &comelec_config(bucket, enable_pdfs),
            "BANGKOK PE",
        )
        .expect("the COMELEC template renders");
    (pdf, String::from_utf8(html).unwrap())
}

pub(super) fn image_pipe_inputs() -> PipeInputs {
    use crate::cli::{state::Stage, CliRun};
    PipeInputs {
        cli: CliRun {
            stage: "main".into(),
            pipe_id: "images".into(),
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
            pipeline: vec![],
            current_pipe: None,
            previous_pipe: None,
        },
        election_list: vec![],
    }
}

#[test]
fn the_comelec_template_is_plain_handlebars_a_workbook_cell_can_hold() {
    assert!(
        !COMELEC_TEMPLATE.contains('\\'),
        "the workbook reader unescapes backslashes"
    );
    assert!(COMELEC_TEMPLATE.len() < 50_000, "one spreadsheet cell");
    for studio_only in ["pdf_mark", "pdf_text", "[[", "candidate-photos/", "fonts/"] {
        assert!(!COMELEC_TEMPLATE.contains(studio_only), "{studio_only}");
    }
}

#[test]
fn the_comelec_template_draws_the_studio_layout_from_platform_ballot_data() {
    let (pdf, html) = render(BUCKET, false);
    assert!(pdf.is_none());

    // One article per ballot, in the batch's order.
    assert_eq!(html.matches("<article class=\"cb-ballot\"").count(), 2);
    let first = html
        .find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0001\"")
        .unwrap();
    let second = html
        .find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0002\"")
        .unwrap();
    assert!(first < second);

    // Contests in COMELEC ballot order whatever order the data has.
    let (marked, blank) = html[first..].split_at(second - first);
    let at = |name: &str| {
        marked
            .find(&format!("<span class=\"cb-title\">{name}</span>"))
            .unwrap_or_else(|| panic!("{name} missing"))
    };
    assert!(at("PRESIDENT") < at("SENATOR"));
    assert!(at("SENATOR") < at("PARTY LIST"));
    assert!(marked.contains("Vote for 12"));
    assert!(marked.contains("(Bumoto ng hindi hihigit sa 12)"));

    // Every choice has the red circle; only the votes are filled.
    assert_eq!(marked.matches("<div class=\"cb-choice\">").count(), 112);
    assert_eq!(marked.matches("cb-oval cb-marked\"></span>").count(), 14);
    assert_eq!(blank.matches("cb-oval cb-marked\"></span>").count(), 0);
    assert!(blank.contains("BLANK"));
    assert!(html.contains("border: 1.2pt solid #f25746"));
    assert!(html.contains("background: #dae8cf"));
    assert!(html.contains("column-count: 4"));

    // Numbered in custom order; portraits from the public bucket, none for
    // parties.
    assert!(marked.contains("1. DELA CRUZ, JUAN"));
    assert!(marked.contains("50. NAVARRO, PEDRO"));
    assert!(marked.contains("60. SAMPLE PARTY 60"));
    assert!(marked.contains(&format!(
        "<img class=\"cb-photo\" src=\"{BUCKET}/tenant-t/document-sen-00/sen-00.svg\" alt=\"\">"
    )));
    assert_eq!(marked.matches("class=\"cb-photo\"").count(), 52);

    // The header names the election, precinct and area, never a voter.
    for expected in [
        "MAY 12, 2025 NATIONAL AND LOCAL ELECTIONS",
        "Clustered Precinct ID: 0001A",
        "Precinct: APTH0001",
        "Area: BANGKOK PE",
        "Version 0.0.0-synthetic",
    ] {
        assert!(
            html.to_uppercase().contains(&expected.to_uppercase()),
            "{expected}"
        );
    }
}

/// Through the pipe's PDF renderer, as the tally does. Runs where CI provides
/// the test browser. `COMELEC_BALLOT_SAMPLE_DIR` keeps the HTML and PDF, and
/// `COMELEC_BALLOT_SAMPLE_BUCKET` points the photos and seal at a real bucket.
#[test]
fn the_comelec_template_renders_one_sheet_per_ballot_page_to_pdf() {
    let bucket = std::env::var("COMELEC_BALLOT_SAMPLE_BUCKET").unwrap_or(BUCKET.into());
    let (pdf, html) = render(&bucket, true);
    let pdf = pdf.expect("a PDF");
    if let Ok(dir) = std::env::var("COMELEC_BALLOT_SAMPLE_DIR") {
        fs::create_dir_all(&dir).unwrap();
        fs::write(Path::new(&dir).join("comelec-ballot-images.pdf"), &pdf).unwrap();
        fs::write(Path::new(&dir).join("comelec-ballot-images.html"), &html).unwrap();
    }
    assert!(pdf.starts_with(b"%PDF-"));
    const PAGE: &[u8] = b"/Type /Page";
    let pages = pdf
        .windows(PAGE.len() + 1)
        .filter(|window| window.starts_with(PAGE) && window[PAGE.len()] != b's')
        .count();
    // Each ballot starts a new sheet; a full ballot runs onto a second.
    assert!(pages >= 3, "{pages} pages");
}
