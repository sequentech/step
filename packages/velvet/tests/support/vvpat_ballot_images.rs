// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! VVPAT, the second type of ballot images (sequentech/meta#15669): the same
//! pipe and data as the ballot images with the VVPAT template.

use super::comelec_tests::{
    comelec_ballot, comelec_ballots, comelec_contests, comelec_election, image_pipe_inputs,
};
use super::*;
use crate::config::ballot_images_config::{DEFAULT_VVPAT_TEMPLATE, DEFAULT_VVPAT_TITLE};
use crate::pipes::generate_reports::{COPY_NUMBER_VAR, COPY_TOTAL_VAR};

const SYSTEM_TEMPLATE: &str = include_str!("../../src/resources/ballot_images_system.hbs");

fn render(config: &PipeConfigBallotImages) -> String {
    let contests = comelec_contests();
    let election = comelec_election(&contests);
    let ballots = convert_ballots(&election, comelec_ballots(&contests)).unwrap();
    let (pdf, html) = MCBallotImages::new(image_pipe_inputs())
        .print_ballot_images(&ballots, &contests, &election, config, "BANGKOK PE")
        .expect("renders");
    assert!(pdf.is_none());
    String::from_utf8(html).unwrap()
}

fn no_pdf(mut config: PipeConfigBallotImages) -> PipeConfigBallotImages {
    config.enable_pdfs = false;
    config.system_template = SYSTEM_TEMPLATE.into();
    config.execution_annotations = Some(HashMap::from([(
        "app_version".to_string(),
        "0.0.0-synthetic".to_string(),
    )]));
    config
}

#[test]
fn vvpat_renders_one_record_per_ballot_in_ballot_order() {
    let html = render(&no_pdf(PipeConfigBallotImages::vvpat()));
    assert_eq!(html.matches("<div class=\"vvpat-record\"").count(), 2);
    let first = html
        .find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0001\"")
        .unwrap();
    let second = html
        .find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0002\"")
        .unwrap();
    assert!(first < second);
    // The ballot images' contest order (step#4741), not the data's.
    let marked = &html[first..second];
    let at = |name: &str| marked.find(&format!("<div class=\"vvpat-contest-name\">{name}</div>"));
    let order: Vec<usize> = contests_in_order_names()
        .iter()
        .map(|name| at(name).unwrap_or_else(|| panic!("{name} missing")))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(html.contains("VOTER VERIFIED PAPER AUDIT TRAIL"));
    // A4 with several slips a page, not one slip a page.
    assert!(html.contains("@page { size: A4"));
    assert!(html.contains("grid-template-columns: repeat(2, 1fr)"));
    assert!(html.contains(".vvpat-record:nth-child(6n) { break-after: page"));
    let pdf = PipeConfigBallotImages::vvpat().pdf_options.unwrap();
    assert_eq!(
        (pdf.paper_width, pdf.paper_height),
        (Some(8.27), Some(11.69))
    );
    assert_eq!((pdf.margin_top, pdf.margin_left), (Some(0.6), Some(0.5)));
    assert_eq!(pdf.display_header_footer, Some(true));
    // Studio's precinct mapping and version line.
    assert!(html.contains("Clustered Precinct ID: 0001A"));
    assert!(html.contains("Version 0.0.0-synthetic"));
    // A blank ballot is an abstention; every slip carries its QR.
    assert!(html[second..].contains("ABSTENTION"));
    assert_eq!(html.matches("data-qr=").count(), 2);
    // Nothing links a voter: no tracker.
    assert!(!html.to_lowercase().contains("tracker"));
    assert!(html.contains(DEFAULT_VVPAT_TITLE));
}

/// The contest names in the order the ballot images print them.
fn contests_in_order_names() -> Vec<String> {
    let html = render(&no_pdf(PipeConfigBallotImages::mcballot()));
    let mut names: Vec<(usize, String)> = comelec_contests()
        .into_iter()
        .filter_map(|c| {
            let name = c.name.clone().unwrap_or_default();
            html.find(&format!("<strong>{name}</strong>"))
                .map(|at| (at, name))
        })
        .collect();
    names.sort();
    names.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn ballot_images_keep_their_own_template() {
    let images = PipeConfigBallotImages::mcballot();
    assert_eq!(
        images.template,
        include_str!("../../src/resources/ballot_images_user.hbs")
    );
    assert_eq!(
        PipeConfigBallotImages::vvpat().template,
        DEFAULT_VVPAT_TEMPLATE
    );
    assert_ne!(images.template, DEFAULT_VVPAT_TEMPLATE);
    // Same system template and options: only the user template differs.
    let vvpat = PipeConfigBallotImages::vvpat();
    assert_eq!(images.system_template, vvpat.system_template);
    assert_eq!(images.enable_pdfs, vvpat.enable_pdfs);
    let html = render(&no_pdf(images));
    assert!(!html.contains("vvpat-record"));
}

#[test]
fn an_unvoted_contest_prints_no_vote() {
    let contests = comelec_contests();
    let election = comelec_election(&contests);
    let (senate, party, president) = (&contests[0], &contests[1], &contests[2]);
    let partial = comelec_ballot(
        "PARTIAL-0001",
        &[
            (senate, vec![]),
            (party, vec![]),
            (president, vec!["pres-00".into()]),
        ],
    );
    let ballots = convert_ballots(&election, vec![partial]).unwrap();
    let (_, html) = MCBallotImages::new(image_pipe_inputs())
        .print_ballot_images(
            &ballots,
            &contests,
            &election,
            &no_pdf(PipeConfigBallotImages::vvpat()),
            "BANGKOK PE",
        )
        .unwrap();
    let html = String::from_utf8(html).unwrap();
    assert_eq!(html.matches(">NO VOTE<").count(), 2);
    assert!(!html.contains("ABSTENTION"));
}

#[test]
fn an_invalid_ballot_prints_null_ballot_only() {
    let contests = comelec_contests();
    let election = comelec_election(&contests);
    let mut null = comelec_ballot("NULL-0001", &[(&contests[2], vec!["pres-00".into()])]);
    null.is_explicit_invalid = true;
    let ballots = convert_ballots(&election, vec![null]).unwrap();
    let (_, html) = MCBallotImages::new(image_pipe_inputs())
        .print_ballot_images(
            &ballots,
            &contests,
            &election,
            &no_pdf(PipeConfigBallotImages::vvpat()),
            "BANGKOK PE",
        )
        .unwrap();
    let html = String::from_utf8(html).unwrap();
    assert!(html.contains("NULL BALLOT"));
    assert!(!html.contains("class=\"vvpat-contest-name\""));
}

/// The slips read the copy from the data's annotations through `../`, as
/// they read the configuration stamp.
#[test]
fn a_vvpat_printed_in_several_copies_numbers_each_slip() {
    let mut config = no_pdf(PipeConfigBallotImages::vvpat());
    config.execution_annotations = Some(HashMap::from([
        (COPY_NUMBER_VAR.to_string(), "2".to_string()),
        (COPY_TOTAL_VAR.to_string(), "7".to_string()),
    ]));
    let html = render(&config);
    assert_eq!(html.matches("<div>Copy 2 of 7</div>").count(), 2, "{html}");
    let single = render(&no_pdf(PipeConfigBallotImages::vvpat()));
    assert!(!single.contains("Copy "), "{single}");
}
