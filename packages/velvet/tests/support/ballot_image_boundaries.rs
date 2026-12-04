// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Receipt content must preserve selected candidates and deterministic ordering.
//! These internal tests inspect private presentation helpers without exposing
//! them as public API or requiring a browser for every formatting edge case.

use super::*;
use crate::cli::{state::Stage, CliRun};
use crate::pipes::pipe_inputs::InputContestConfig;
use sequent_core::ballot::CandidatePresentation;
use sequent_core::ballot_codec::multi_ballot::{DecodedContestChoice, DecodedContestChoices};
use serde_json::json;
use tempfile::tempdir;
use uuid::Uuid;

const STAGE_ID: &str = "main";
const PIPE_ID: &str = "images";
const ZERO_BATCH_ERROR: &str = "Receipt max_items_per_report must be greater than zero";

fn candidate(id: &str, name: &str) -> Candidate {
    Candidate {
        id: id.into(),
        name: Some(name.into()),
        ..Default::default()
    }
}

fn contest() -> Contest {
    Contest {
        id: Uuid::from_u128(1).to_string(),
        name: Some("Council".into()),
        max_votes: 2,
        candidates: vec![candidate("ada", "Ada"), candidate("bea", "Bea")],
        ..Default::default()
    }
}

fn election() -> InputElectionConfig {
    InputElectionConfig {
        id: Uuid::from_u128(2),
        name: "Council election".into(),
        alias: "Council".into(),
        description: String::new(),
        dates: None,
        annotations: HashMap::new(),
        election_event_annotations: HashMap::new(),
        ballot_styles: vec![],
        contest_list: vec![InputContestConfig {
            id: Uuid::from_u128(1),
            election_id: Uuid::from_u128(2),
            contest: contest(),
            area_list: vec![],
            path: PathBuf::new(),
        }],
        path: PathBuf::new(),
        census: 10,
        total_votes: 2,
        areas: vec![],
        presentation: None,
    }
}

fn ballot(selected: &[&str]) -> DecodedBallotChoices {
    DecodedBallotChoices {
        is_explicit_invalid: false,
        is_blank_ballot: false,
        serial_number: Some("000000001".into()),
        choices: vec![DecodedContestChoices {
            contest_id: Uuid::from_u128(1).to_string(),
            is_explicit_invalid: false,
            choices: selected
                .iter()
                .map(|id| DecodedContestChoice((*id).into()))
                .collect(),
            invalid_errors: vec![],
            invalid_alerts: vec![],
        }],
    }
}

fn image_pipe() -> MCBallotImages {
    MCBallotImages::new(PipeInputs {
        cli: CliRun {
            stage: STAGE_ID.into(),
            pipe_id: PIPE_ID.into(),
            config: PathBuf::new(),
            input_dir: PathBuf::new(),
            output_dir: PathBuf::new(),
        },
        root_path_config: PathBuf::new(),
        root_path_ballots: PathBuf::new(),
        root_path_tally_sheets: PathBuf::new(),
        root_path_database: PathBuf::new(),
        stage: Stage {
            name: STAGE_ID.into(),
            pipeline: vec![],
            current_pipe: None,
            previous_pipe: None,
        },
        election_list: vec![],
    })
}

#[test]
fn receipt_conversion_keeps_unselected_candidates_and_rejects_unknown_identities() {
    let election = election();
    let bridges = convert_ballots(&election, vec![ballot(&["bea"])]).unwrap();
    let choices = &bridges[0].choices[0].choices;
    assert_eq!(
        choices
            .iter()
            .map(|c| (c.id.as_str(), c.selected))
            .collect::<Vec<_>>(),
        [("ada", -1), ("bea", 1)]
    );
    assert!(convert_ballots(&election, vec![ballot(&["unknown"])]).is_err());

    let mut wrong_contest = ballot(&["ada"]);
    wrong_contest.choices[0].contest_id = Uuid::from_u128(3).to_string();
    assert!(convert_ballots(&election, vec![wrong_contest]).is_err());
}

#[test]
fn candidate_order_uses_aliases_case_insensitively_and_custom_positions_when_requested() {
    let contest = contest();
    let bridges = convert_ballots(&election(), vec![ballot(&["ada"])]).unwrap();
    let mut choices = DecodedChoice::from_dvcs(&bridges[0].choices[0], &contest);
    choices[0].candidate.as_mut().unwrap().alias = Some("Zulu".into());
    // Uppercase Z sorts before lowercase a bytewise; the receipt contract is
    // case-insensitive and must put alpha first.
    choices[1].candidate.as_mut().unwrap().name = Some("alpha".into());
    sort_candidates(&mut choices, CandidatesOrder::Alphabetical);
    assert_eq!(
        choices
            .iter()
            .map(|c| c.choice.id.as_str())
            .collect::<Vec<_>>(),
        ["bea", "ada"]
    );

    choices[0].candidate.as_mut().unwrap().presentation = Some(CandidatePresentation {
        sort_order: Some(2),
        ..Default::default()
    });
    choices[1].candidate.as_mut().unwrap().presentation = Some(CandidatePresentation {
        sort_order: Some(1),
        ..Default::default()
    });
    sort_candidates(&mut choices, CandidatesOrder::Custom);
    assert_eq!(
        choices
            .iter()
            .map(|c| c.choice.id.as_str())
            .collect::<Vec<_>>(),
        ["ada", "bea"]
    );
    // Start with a non-canonical snapshot: sorting again by name or custom
    // order must fail this preservation check.
    choices[0].candidate.as_mut().unwrap().name = Some("Alpha".into());
    choices[1].candidate.as_mut().unwrap().name = Some("Zulu".into());
    choices.reverse();
    sort_candidates(&mut choices, CandidatesOrder::Random);
    assert_eq!(
        choices
            .iter()
            .map(|c| c.choice.id.as_str())
            .collect::<Vec<_>>(),
        ["bea", "ada"],
        "receipts must preserve their snapshot rather than randomizing again"
    );
}

#[test]
fn missing_candidate_metadata_has_a_deterministic_sort_position() {
    let bridges = convert_ballots(&election(), vec![ballot(&["ada"])]).unwrap();
    let mut choices = DecodedChoice::from_dvcs(&bridges[0].choices[0], &contest());
    choices[1].candidate = None;
    sort_candidates(&mut choices, CandidatesOrder::Alphabetical);
    assert_eq!(choices[0].choice.id, "bea");
    // Alphabetical sorting moved the missing metadata to index 0. Index 1 is
    // Ada's populated entry; the next check exercises a different ordering.
    assert!(choices[0].candidate.is_none());
    assert_eq!(choices[1].choice.id, "ada");
    choices[1].candidate.as_mut().unwrap().presentation = Some(CandidatePresentation {
        sort_order: Some(4),
        ..Default::default()
    });
    sort_candidates(&mut choices, CandidatesOrder::Custom);
    assert_eq!(choices[0].choice.id, "bea");
}

#[test]
fn qr_content_lists_selected_names_and_distinguishes_abstention() {
    let contest = contest();
    let bridges = convert_ballots(&election(), vec![ballot(&["ada"])]).unwrap();
    let mut data = vec![ContestData {
        decoded_choices: DecodedChoice::from_dvcs(&bridges[0].choices[0], &contest),
        contest,
        undervotes: 1,
        overvotes: 0,
        digital_signature: None,
        sign_data: None,
        page_number: Some(1),
    }];
    assert_eq!(qr_encode_choices(&data, "Receipt"), "Receipt:Council:Ada");
    data[0].decoded_choices[0].choice.selected = -1;
    assert!(data[0].is_blank());
    assert_eq!(qr_encode_choices(&data, "Receipt"), "Receipt:ABSTENTION");
    assert_eq!(qr_encode_choices(&vec![], "Receipt"), "Receipt:ABSTENTION");
}

/// Two contests whose names sort against their ballot positions: "Zeta
/// Council" is first on the ballot, "Alpha Board" second, and the ballot
/// data lists them the other way round.
fn two_contest_election() -> (Vec<Contest>, InputElectionConfig, DecodedBallotChoices) {
    let positioned = |n: u128, name: &str, position: i64, candidate_id: &str| {
        let mut contest = Contest {
            id: Uuid::from_u128(n).to_string(),
            name: Some(name.into()),
            max_votes: 1,
            candidates: vec![candidate(candidate_id, &candidate_id.to_uppercase())],
            ..Default::default()
        };
        let mut presentation = contest.presentation.clone().unwrap_or_default();
        presentation.sort_order = Some(position);
        contest.presentation = Some(presentation);
        contest
    };
    let alpha = positioned(1, "Alpha Board", 2, "ann");
    let zeta = positioned(3, "Zeta Council", 1, "zoe");
    let mut election = election();
    election.annotations = HashMap::from([("miru:precinct-code".into(), "P1".into())]);
    election.contest_list = [&alpha, &zeta]
        .iter()
        .map(|contest| InputContestConfig {
            id: Uuid::parse_str(&contest.id).unwrap(),
            election_id: election.id,
            contest: (*contest).clone(),
            area_list: vec![],
            path: PathBuf::new(),
        })
        .collect();
    let marked = DecodedBallotChoices {
        is_explicit_invalid: false,
        is_blank_ballot: false,
        serial_number: Some("000000001".into()),
        choices: [(&alpha, "ann"), (&zeta, "zoe")]
            .iter()
            .map(|(contest, id)| DecodedContestChoices {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                choices: vec![DecodedContestChoice((*id).into())],
                invalid_errors: vec![],
                invalid_alerts: vec![],
            })
            .collect(),
    };
    (vec![alpha, zeta], election, marked)
}

#[test]
fn each_contest_carries_its_own_signature_in_ballot_order() {
    let (contests, election, marked) = two_contest_election();
    let ballots = convert_ballots(&election, vec![marked]).unwrap();
    let mut config = PipeConfigBallotImages::mcballot();
    config.enable_pdfs = false;
    config.extra_data = json!({"title":"Receipt"});
    config.acm_key = Some(sequent_core::signatures::ecies_encrypt::EciesKeyPair {
        private_key_pem: "test key".into(),
        public_key_pem: "test key".into(),
    });
    config.template = "{{#each data.ballot_data}}{{encoded_vote}}\n\
        {{#each contest_choices}}{{contest.name}}|{{page_number}}|{{sign_data}}|{{digital_signature}}\n\
        {{/each}}{{/each}}"
        .into();
    config.system_template = "{{{rendered_user_template}}}".into();
    // Signs each request's own data, so a signature tells whose it is.
    let signer = |_: &sequent_core::signatures::ecies_encrypt::EciesKeyPair,
                  requests: &[SignRequest]| {
        Ok(requests
            .iter()
            .map(|request| (request.id.clone(), format!("sig({})", request.data)))
            .collect::<HashMap<String, String>>())
    };
    let (_, html) = image_pipe()
        .print_ballot_images_signed_by(&ballots, &contests, &election, &config, "North", signer)
        .unwrap();
    let html = String::from_utf8(html).unwrap();
    let lines: Vec<&str> = html.lines().collect();

    // The QR lists the contests in ballot order, not Z to A nor as stored.
    assert_eq!(lines[0], "Receipt:Zeta Council:ZOE:Alpha Board:ANN");
    // Pages follow the ballot, and every contest's signature is over its
    // own sign data, which names its own page.
    let rows: Vec<Vec<&str>> = lines[1..3]
        .iter()
        .map(|line| line.split('|').collect())
        .collect();
    assert_eq!(rows[0][0], "Zeta Council");
    assert_eq!(rows[1][0], "Alpha Board");
    for (row, page) in rows.iter().zip(["1", "2"]) {
        assert_eq!(row[1], page);
        assert!(row[2].ends_with(&format!(":{page}")), "{}", row[2]);
        assert_eq!(row[3], format!("sig({})", row[2]));
    }
}

#[test]
fn contests_without_a_position_follow_the_positioned_ones_by_name() {
    let (mut contests, _, _) = two_contest_election();
    contests.push(Contest {
        id: Uuid::from_u128(4).to_string(),
        name: Some("Beta Panel".into()),
        ..Default::default()
    });
    contests.push(Contest {
        id: Uuid::from_u128(5).to_string(),
        name: Some("Aster Panel".into()),
        ..Default::default()
    });
    let map: HashMap<String, Contest> =
        contests.iter().map(|c| (c.id.clone(), c.clone())).collect();
    let choices: Vec<DecodedVoteContest> = contests
        .iter()
        .map(|contest| DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: vec![],
        })
        .collect();
    let names: Vec<String> = contests_in_ballot_order(&choices, &map)
        .iter()
        .map(|choice| map[&choice.contest_id].name.clone().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Zeta Council", "Alpha Board", "Aster Panel", "Beta Panel"]
    );
}

#[test]
fn html_receipts_escape_names_and_can_disable_pdf_rendering() {
    let mut contest = contest();
    contest.candidates[0].name = Some("<Ada & Co>".into());
    let election = election();
    let ballots = convert_ballots(&election, vec![ballot(&["ada"])]).unwrap();
    let mut config = PipeConfigBallotImages::mcballot();
    config.enable_pdfs = false;
    config.extra_data = json!({"title":"Receipt"});
    config.template = "{{#each data.ballot_data}}{{encoded_vote}}{{/each}}".into();
    config.system_template = "<main>{{{rendered_user_template}}}</main>".into();
    let (pdf, html) = image_pipe()
        .print_ballot_images(&ballots, &vec![contest], &election, &config, "North")
        .unwrap();
    assert!(pdf.is_none());
    assert_eq!(
        String::from_utf8(html).unwrap(),
        "<main>Receipt:Council:&lt;Ada &amp; Co&gt;</main>"
    );

    config.template = "{{#if}}".into();
    assert!(image_pipe()
        .print_ballot_images(
            &ballots,
            &vec![self::contest()],
            &election,
            &config,
            "North"
        )
        .is_err());
}

#[tokio::test]
async fn manifest_csv_quotes_special_characters_and_replaces_old_content() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("manifest.csv");
    let records = vec![BallotCsvData {
        file_name: "ballot,\"north\".pdf".into(),
        hash: "digest".into(),
    }];
    write_file_hash_csv(records.clone(), path.clone(), None)
        .await
        .unwrap();
    let unstamped = "file_name,hash\n\"ballot,\"\"north\"\".pdf\",digest\n";
    assert_eq!(fs::read_to_string(&path).unwrap(), unstamped);

    // For an event imported from a signed configuration the same file
    // follows one comment line, and reads back the same.
    let stamp = sequent_core::election_config::manifest::ConfigurationStamp {
        external_id: "ov-2028".into(),
        revision: 3,
        manifest_sha256: "ab".repeat(32),
        template_sha256: "cd".repeat(32),
    };
    write_file_hash_csv(records, path.clone(), Some(&stamp))
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!(
            "# Configuration revision 3, manifest SHA-256 {}\n{unstamped}",
            "ab".repeat(32)
        )
    );
    let mut reader =
        crate::pipes::report_manifest::csv_report_reader(fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(
        reader.headers().unwrap().iter().collect::<Vec<_>>(),
        ["file_name", "hash"]
    );
    let rows: Vec<csv::StringRecord> = reader
        .records()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(&rows[0][0], "ballot,\"north\".pdf");

    write_file_hash_csv(vec![], path.clone(), None)
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "file_name,hash\n");
    assert!(
        write_file_hash_csv(vec![], directory.path().to_path_buf(), None)
            .await
            .is_err()
    );
}

/// A single area keeps the real file-to-PDF path cheap. The template has no
/// network assets, so a disconnected worker can still verify every artifact.
fn file_image_pipe(root: &Path, ballots: &[DecodedBallotChoices]) -> MCBallotImages {
    file_image_pipe_with(
        root,
        ballots,
        "{{#each data.ballot_data}}<p>{{encoded_vote}}</p>{{/each}}",
    )
}

/// [`file_image_pipe`] drawing its ballots with `template`.
fn file_image_pipe_with(
    root: &Path,
    ballots: &[DecodedBallotChoices],
    template: &str,
) -> MCBallotImages {
    use crate::config::PipeConfig;
    use crate::pipes::pipe_inputs::{AreaConfig, InputAreaConfig};
    use sequent_core::types::templates::ReportOptions;

    let mut pipe = image_pipe();
    pipe.pipe_inputs.cli.output_dir = root.into();
    let mut election = election();
    let area_id = Uuid::from_u128(3);
    let area = AreaConfig {
        id: area_id,
        name: "North".into(),
        tenant_id: Uuid::from_u128(4),
        election_event_id: Uuid::from_u128(5),
        election_id: election.id,
        census: 10,
        parent_id: None,
        auditable_votes: 2,
        votes_by_channel: None,
    };
    election.areas = vec![(&area).into()];
    election.areas[0].annotations = Some(json!({"miru:area-station-id": "STATION"}));
    election.annotations = HashMap::from([
        ("miru:precinct-code".into(), "POST".into()),
        ("clustered_precint_id".into(), "CLUSTER".into()),
    ]);
    election.contest_list[0].area_list = vec![InputAreaConfig {
        id: area_id,
        election_id: election.id,
        contest_id: Uuid::from_u128(1),
        census: 10,
        auditable_votes: 2,
        path: root.into(),
        area,
    }];

    let input = PipeInputs::mcballots_path(
        &root.join(PipeNameOutputDir::DecodeMCBallots.as_ref()),
        &election.id,
        &area_id,
    );
    fs::create_dir_all(&input).unwrap();
    fs::write(
        input.join(OUTPUT_DECODED_BALLOTS_FILE),
        serde_json::to_vec(ballots).unwrap(),
    )
    .unwrap();

    let mut config = PipeConfigBallotImages::mcballot();
    config.template = template.into();
    config.system_template =
        "<!doctype html><html><body>{{{rendered_user_template}}}</body></html>".into();
    config.extra_data = json!({"title": "Receipt"});
    config.report_options = Some(ReportOptions {
        max_items_per_report: Some(2),
        max_threads: Some(1),
        ..Default::default()
    });
    pipe.pipe_inputs.stage.current_pipe = Some(PipeName::MCBallotImages);
    pipe.pipe_inputs.stage.pipeline = vec![PipeConfig {
        id: PIPE_ID.into(),
        pipe: PipeName::MCBallotImages,
        config: Some(serde_json::to_value(config).unwrap()),
    }];
    pipe.pipe_inputs.election_list = vec![election];
    pipe
}

fn image_output(root: &Path) -> PathBuf {
    PipeInputs::mcballots_path(
        &root.join(PipeNameOutputDir::MCBallotImages.as_ref()),
        &Uuid::from_u128(2),
        &Uuid::from_u128(3),
    )
}

#[test]
fn pdf_batches_publish_matching_html_serial_ranges_and_a_complete_manifest() {
    let directory = tempdir().unwrap();
    let ballots: Vec<_> = [1, 2, 3]
        .into_iter()
        .map(|serial| {
            let mut ballot = ballot(&["ada"]);
            ballot.serial_number = Some(format!("{serial:09}"));
            ballot
        })
        .collect();
    let pipe = file_image_pipe(directory.path(), &ballots);
    pipe.exec().unwrap();

    // Three ballots at two per batch must produce exactly two PDFs. Check the
    // manifest against actual bytes, not just the existence of output files.
    let output = image_output(directory.path());
    let mut reader = csv::Reader::from_path(output.join("ballots_files.csv")).unwrap();
    assert_eq!(
        reader.headers().unwrap().iter().collect::<Vec<_>>(),
        ["file_name", "hash"]
    );
    let mut rows = reader
        .records()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    rows.sort_by(|left, right| left[0].cmp(&right[0]));
    assert_eq!(rows.len(), 2);
    for (row, range) in rows
        .iter()
        .zip(["000000001-000000002", "000000003-000000003"])
    {
        let bytes = fs::read(output.join(&row[0])).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        let digest = hex::encode(hash_sha256(&bytes).unwrap());
        assert_eq!(
            row[0],
            format!("ballots_POST_STATION_CLUSTER_{range}_{digest}.pdf")
        );
        // The existing manifest contract hashes the filename, whose suffix
        // carries the content digest. Assert both links in that chain.
        assert_eq!(row[1], hash_b64(row[0].as_bytes()).unwrap());
    }
    for (batch, expected) in [(0, 2), (1, 1)] {
        let html = fs::read_to_string(output.join(format!("ballots_batch-{batch}.html"))).unwrap();
        assert_eq!(html.matches("Receipt:Council:Ada").count(), expected);
    }
}

#[test]
fn an_empty_area_still_produces_a_pdf_with_the_empty_serial_range() {
    let directory = tempdir().unwrap();
    file_image_pipe(directory.path(), &[]).exec().unwrap();
    let output = image_output(directory.path());
    let mut reader = csv::Reader::from_path(output.join("ballots_files.csv")).unwrap();
    let rows = reader
        .records()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0][0].contains("_000000000-000000000_"));
    assert!(fs::read(output.join(&rows[0][0]))
        .unwrap()
        .starts_with(b"%PDF-"));
    assert!(output.join("ballots_batch-0.html").exists());
}

#[test]
fn invalid_receipt_templates_fail_the_pipe_instead_of_reporting_success() {
    let directory = tempdir().unwrap();
    let mut pipe = file_image_pipe(directory.path(), &[ballot(&["ada"])]);
    let config = pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap();
    config["template"] = json!("{{#if}}");
    config["enable_pdfs"] = json!(false);
    assert!(
        pipe.exec().is_err(),
        "missing receipts must fail the pipeline"
    );
    assert!(!image_output(directory.path())
        .join("ballots_files.csv")
        .exists());
}

#[test]
fn zero_batch_size_is_a_configuration_error_instead_of_a_panic() {
    let directory = tempdir().unwrap();
    let mut pipe = file_image_pipe(directory.path(), &[ballot(&["ada"])]);
    let config = pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap();
    config["report_options"]["max_items_per_report"] = json!(0);
    config["enable_pdfs"] = json!(false);
    assert!(matches!(pipe.exec(), Err(Error::UnexpectedError(message))
        if message == ZERO_BATCH_ERROR));
}

#[test]
fn receipt_batch_configuration_is_validated_even_without_input_files() {
    for empty_election in [false, true] {
        let directory = tempdir().unwrap();
        let mut pipe = file_image_pipe(directory.path(), &[]);
        fs::remove_dir_all(
            directory
                .path()
                .join(PipeNameOutputDir::DecodeMCBallots.as_ref()),
        )
        .unwrap();
        if empty_election {
            pipe.pipe_inputs.election_list.clear();
        }
        let config = pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap();
        config["enable_pdfs"] = json!(false);
        config["report_options"]["max_items_per_report"] = json!(1);
        assert!(
            pipe.exec().is_ok(),
            "missing input is allowed with valid configuration"
        );
        pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap()["report_options"]
            ["max_items_per_report"] = json!(0);
        assert!(matches!(pipe.exec(), Err(Error::UnexpectedError(message))
            if message == ZERO_BATCH_ERROR));
    }
}

#[test]
fn the_images_of_a_signed_configuration_get_the_hash_manifest_of_their_folder() {
    use sequent_core::election_config::manifest::{sha256_hex, ReportManifest};

    let manifest_name = "report-manifest.json";
    let ballots: Vec<_> = [1, 2, 3]
        .into_iter()
        .map(|serial| {
            let mut ballot = ballot(&["ada"]);
            ballot.serial_number = Some(format!("{serial:09}"));
            ballot
        })
        .collect();

    let unsigned = tempdir().unwrap();
    let mut pipe = file_image_pipe(unsigned.path(), &ballots);
    pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap()["enable_pdfs"] = json!(false);
    pipe.exec().unwrap();
    assert!(!image_output(unsigned.path()).join(manifest_name).exists());
    assert_eq!(
        fs::read_to_string(image_output(unsigned.path()).join("ballots_files.csv")).unwrap(),
        "file_name,hash\n"
    );

    let signed = tempdir().unwrap();
    let mut pipe = file_image_pipe(signed.path(), &ballots);
    let config = pipe.pipe_inputs.stage.pipeline[0].config.as_mut().unwrap();
    config["enable_pdfs"] = json!(false);
    config["configuration"] = json!({
        "external_id": "ov-2028",
        "revision": 3,
        "manifest_sha256": "ab".repeat(32),
        "template_sha256": "cd".repeat(32),
    });
    pipe.exec().unwrap();

    let output = image_output(signed.path());
    let manifest: ReportManifest =
        serde_json::from_slice(&fs::read(output.join(manifest_name)).unwrap()).unwrap();
    assert_eq!(manifest.report_type, "BALLOT_IMAGES");
    assert_eq!(manifest.configuration.revision, 3);
    assert_eq!(manifest.configuration.manifest_sha256, "ab".repeat(32));
    let names: Vec<&str> = manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "ballots_batch-0.html",
            "ballots_batch-1.html",
            "ballots_files.csv"
        ]
    );
    for file in &manifest.files {
        let written = fs::read(output.join(&file.path)).unwrap();
        assert_eq!(file.size, written.len() as u64);
        assert_eq!(file.sha256, sha256_hex(&written));
    }
    let index = fs::read_to_string(output.join("ballots_files.csv")).unwrap();
    assert!(
        index.starts_with(&format!(
            "# Configuration revision 3, manifest SHA-256 {}\nfile_name,hash\n",
            "ab".repeat(32)
        )),
        "{index}"
    );
}

/// The reusable template in `templates/ballot_images` (sequentech/meta#15511).
const WORKBOOK_TEMPLATE: &str =
    include_str!("../../templates/ballot_images/ballot_images_template.hbs");
const EVENT_ALIAS: &str = "ballot-images";
const ELECTION_ALIAS: &str = "ballot-images-council";
const ELECTION_ONLY_MARK: &str = "election-scoped template";

/// A synthetic workbook configured as the README says: the template in a
/// Templates row and an event-wide BALLOT_IMAGES Reports row naming it. Plus a
/// second, election-scoped BALLOT_IMAGES row with its own template, which the
/// tally must not pick.
fn configured_workbook() -> sequent_core::election_config::Bundle {
    use sequent_core::election_config::{
        build, sources::Sources, BuildOptions, Cell, Sheet, TemplateSet, Workbook,
    };

    let text = |value: &str| Cell::text(value);
    let sheets: Vec<(&str, Vec<Vec<Cell>>)> = vec![
        (
            "ElectionEvent",
            vec![
                vec![text("external_id"), text("presentation.i18n.en.name")],
                vec![text("synthetic-2027"), text("Synthetic Election 2027")],
            ],
        ),
        (
            "Elections",
            vec![vec![text("external_id")], vec![text("council-election")]],
        ),
        (
            "Contests",
            vec![
                vec![text("external_id"), text("election.external_id")],
                vec![text("council"), text("council-election")],
            ],
        ),
        (
            "Areas",
            vec![
                vec![text("external_id"), text("name")],
                vec![text("area-north"), text("North")],
            ],
        ),
        (
            "AreaContests",
            vec![
                vec![text("area.external_id"), text("contest.external_id")],
                vec![text("area-north"), text("council")],
            ],
        ),
        (
            "Templates",
            vec![
                vec![
                    text("alias"),
                    text("name"),
                    text("type"),
                    text("template.document"),
                ],
                vec![
                    text(EVENT_ALIAS),
                    text("Ballot images"),
                    text("BALLOT_IMAGES"),
                    text(WORKBOOK_TEMPLATE),
                ],
                vec![
                    text(ELECTION_ALIAS),
                    text("Council ballot images"),
                    text("BALLOT_IMAGES"),
                    text(format!("<p>{ELECTION_ONLY_MARK}</p>").as_str()),
                ],
            ],
        ),
        (
            "Reports",
            vec![
                vec![
                    text("report_type"),
                    text("election.external_id"),
                    text("template.alias"),
                    text("output_formats"),
                ],
                vec![
                    text("BALLOT_IMAGES"),
                    text("council-election"),
                    text(ELECTION_ALIAS),
                    text("pdf"),
                ],
                vec![
                    text("BALLOT_IMAGES"),
                    Cell::Blank,
                    text(EVENT_ALIAS),
                    text("pdf"),
                ],
            ],
        ),
    ];
    let workbook = Workbook::new(
        sheets
            .into_iter()
            .map(|(name, grid)| Sheet::from_grid(name, &grid).unwrap())
            .collect(),
    )
    .unwrap();
    build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .expect("the workbook builds")
}

/// The tally's template alias for a report (windmill
/// `get_template_alias_for_report`), over the reports CSV the import reads by
/// position (`process_reports_file`: election 1, type 2, alias 3): the first row
/// of that type for the election, else the first event-wide one. Ballot images
/// ask with no election, so only event-wide rows count for them.
fn template_alias_for(
    reports_csv: &[u8],
    report_type: &str,
    election_id: Option<&str>,
) -> Option<String> {
    let rows = csv::Reader::from_reader(reports_csv)
        .records()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    let first = |election: Option<&str>| {
        rows.iter().find(|row| {
            &row[2] == report_type
                && match election {
                    None => row[1].is_empty(),
                    Some(id) => &row[1] == id,
                }
        })
    };
    let row = match election_id {
        Some(id) => first(Some(id)).or_else(|| first(None)),
        None => first(None),
    };
    row.map(|row| row[3].to_string())
        .filter(|alias| !alias.is_empty())
}

/// What the tally renders ballot images with for `bundle`: its exported files
/// read back the way the platform imports them, then the alias looked up and
/// joined to the stored template's `document`.
fn looked_up_document(
    bundle: &sequent_core::election_config::Bundle,
    election_id: Option<&str>,
) -> String {
    use sequent_core::election_config::{layout, package_templates};
    use sequent_core::types::templates::SendTemplateBody;

    let files = layout(bundle);
    let reports = files
        .importable
        .iter()
        .find(|file| file.name.starts_with("export_reports"))
        .expect("the reports CSV");
    let alias = template_alias_for(&reports.bytes, "BALLOT_IMAGES", election_id)
        .expect("a BALLOT_IMAGES report with a template");

    let templates_name = format!("export_templates-{}.csv", bundle.tenant_id);
    let templates = files
        .auxiliary
        .iter()
        .find(|file| file.name == templates_name)
        .expect("the templates CSV");
    let stored = package_templates::read(&templates.bytes)
        .unwrap()
        .into_iter()
        .find(|template| template.alias == alias)
        .expect("the report's template");
    assert_eq!(stored.template_type, "BALLOT_IMAGES");
    serde_json::from_value::<SendTemplateBody>(stored.template)
        .unwrap()
        .document
        .expect("a document")
}

/// The round trip the README promises: the template, pasted into a workbook's
/// Templates sheet and named by a Reports row, is what the tally looks up, and
/// it renders synthetic ballots through the ballot images pipe.
#[test]
fn a_workbook_ballot_images_template_imports_and_renders() {
    // The reader turns a literal backslash-n or backslash-quote into a newline
    // or a quote, so a backslash anywhere would be a silent edit.
    assert!(!WORKBOOK_TEMPLATE.contains('\\'));

    let bundle = configured_workbook();
    // The event-wide row wins for ballot images, which ask with no election;
    // the cell's outer whitespace is all the reader drops.
    let document = looked_up_document(&bundle, None);
    assert_eq!(document, WORKBOOK_TEMPLATE.trim());
    // The election-scoped row is real, and is what an election would get.
    let reports = bundle.reports.as_ref().expect("the Reports rows");
    let column = |name: &str| reports.columns.iter().position(|c| c == name).unwrap();
    let scoped = reports
        .rows
        .iter()
        .find(|row| row[column("template_alias")] == ELECTION_ALIAS)
        .expect("the election-scoped row");
    let election_id = &scoped[column("election_id")];
    assert!(!election_id.is_empty());
    let scoped_document = looked_up_document(&bundle, Some(election_id.as_str()));
    assert!(scoped_document.contains(ELECTION_ONLY_MARK));

    // Render: one marked ballot, one blank one, a name that must be escaped.
    let mut contest = contest();
    contest.candidates[0].name = Some("<Ada & Co>".into());
    let election = election();
    let mut blank = ballot(&[]);
    blank.serial_number = Some("000000002".into());
    let ballots = convert_ballots(&election, vec![ballot(&["ada"]), blank]).unwrap();
    let mut config = PipeConfigBallotImages::mcballot();
    config.enable_pdfs = false;
    config.template = document;
    config.system_template = "<main>{{{rendered_user_template}}}</main>".into();
    config.extra_data = json!({"title": "Ballot images"});
    config.execution_annotations = Some(HashMap::from([(
        "app_version".to_string(),
        "0.0.0-synthetic".to_string(),
    )]));
    let (pdf, html) = image_pipe()
        .print_ballot_images(&ballots, &vec![contest], &election, &config, "North")
        .expect("the template renders");
    assert!(pdf.is_none());
    let html = String::from_utf8(html).unwrap();

    assert_eq!(html.matches("class=\"bi-ballot\"").count(), 2, "{html}");
    for expected in [
        "<h1>Ballot images</h1>",
        "<span class=\"bi-election\">Council election</span>",
        "<span class=\"bi-area\">North</span>",
        "data-ballot-id=\"000000001\"",
        "data-ballot-id=\"000000002\"",
        "<h2>Council</h2>",
        "&lt;Ada &amp; Co&gt;",
        "Undervotes: 1",
        "BLANK",
        "Version 0.0.0-synthetic",
    ] {
        assert!(html.contains(expected), "missing {expected:?} in {html}");
    }
    assert!(!html.contains("<Ada & Co>"), "{html}");
    assert!(!html.contains("INVALID"), "{html}");
    assert!(!html.contains(ELECTION_ONLY_MARK), "{html}");
    // Only the first ballot carries a mark.
    assert_eq!(
        html.matches("<td class=\"bi-mark\">X</td>").count(),
        1,
        "{html}"
    );
}

/// The PDF half of the round trip: the looked-up workbook template, through the
/// pipe's own file output with PDFs on. Runs where CI provides the test browser.
#[test]
fn the_workbook_ballot_images_template_renders_a_pdf_per_batch() {
    let document = looked_up_document(&configured_workbook(), None);
    let directory = tempdir().unwrap();
    let mut blank = ballot(&[]);
    blank.serial_number = Some("000000002".into());
    file_image_pipe_with(directory.path(), &[ballot(&["ada"]), blank], &document)
        .exec()
        .unwrap();

    let output = image_output(directory.path());
    let mut reader = csv::Reader::from_path(output.join("ballots_files.csv")).unwrap();
    let rows = reader
        .records()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    // Two ballots at two per batch: one PDF.
    assert_eq!(rows.len(), 1);
    let bytes = fs::read(output.join(&rows[0][0])).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let digest = hex::encode(hash_sha256(&bytes).unwrap());
    assert_eq!(
        rows[0][0],
        format!("ballots_POST_STATION_CLUSTER_000000001-000000002_{digest}.pdf")
    );
    // The template breaks the page after every ballot. Page objects are
    // `/Type /Page`; the page tree root, `/Type /Pages`, is not one.
    const PAGE: &[u8] = b"/Type /Page";
    let pages = bytes
        .windows(PAGE.len() + 1)
        .filter(|window| window.starts_with(PAGE) && window[PAGE.len()] != b's')
        .count();
    assert!(pages >= 2, "{pages} pages");

    let html = fs::read_to_string(output.join("ballots_batch-0.html")).unwrap();
    assert_eq!(html.matches("class=\"bi-ballot\"").count(), 2, "{html}");
    for expected in [
        "data-ballot-id=\"000000001\"",
        "data-ballot-id=\"000000002\"",
        "<span class=\"bi-area\">North</span>",
        "<td class=\"bi-mark\">X</td>",
        "BLANK",
    ] {
        assert!(html.contains(expected), "missing {expected:?} in {html}");
    }
    eprintln!(
        "ballot images workbook PDF: {} bytes, {pages} pages, sha256 {digest}",
        bytes.len()
    );
}
