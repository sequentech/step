// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! VVPAT, the second type of ballot images (sequentech/meta#15669): the same
//! pipe and data as the ballot images with the VVPAT template.

use super::comelec_tests::{comelec_ballots, comelec_contests, comelec_election, image_pipe_inputs};
use super::*;
use crate::config::ballot_images_config::{DEFAULT_VVPAT_TEMPLATE, DEFAULT_VVPAT_TITLE};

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
    config
}

#[test]
fn vvpat_renders_one_record_per_ballot_in_ballot_order() {
    let html = render(&no_pdf(PipeConfigBallotImages::vvpat()));
    assert_eq!(html.matches("<div class=\"vvpat-record\"").count(), 2);
    let first = html.find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0001\"").unwrap();
    let second = html.find("data-ballot-id=\"BANGKOK-PCG-SAMPLE-0002\"").unwrap();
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
            html.find(&format!("<strong>{name}</strong>")).map(|at| (at, name))
        })
        .collect();
    names.sort();
    names.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn ballot_images_keep_their_own_template() {
    let images = PipeConfigBallotImages::mcballot();
    assert_eq!(images.template, include_str!("../../src/resources/ballot_images_user.hbs"));
    assert_eq!(PipeConfigBallotImages::vvpat().template, DEFAULT_VVPAT_TEMPLATE);
    assert_ne!(images.template, DEFAULT_VVPAT_TEMPLATE);
    // Same system template and options: only the user template differs.
    let vvpat = PipeConfigBallotImages::vvpat();
    assert_eq!(images.system_template, vvpat.system_template);
    assert_eq!(images.enable_pdfs, vvpat.enable_pdfs);
    let html = render(&no_pdf(images));
    assert!(!html.contains("vvpat-record"));
}
