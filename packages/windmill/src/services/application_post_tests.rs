// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const EVENT: &str = "event";

fn area(
    area_id: &str,
    name: &str,
    description: Option<&str>,
    election_id: &str,
    permission_label: Option<&str>,
) -> PostLabelArea {
    PostLabelArea {
        area_id: area_id.to_string(),
        name: name.to_string(),
        description: description.map(str::to_string),
        election_id: election_id.to_string(),
        permission_label: permission_label.map(str::to_string),
    }
}

/// Two Posts: Canberra serves its own country and Vanuatu, Bangkok its own.
fn posts() -> Vec<PostLabelArea> {
    vec![
        area(
            "australia",
            "AUSTRALIA - CANBERRA PE",
            Some("CANBERRA PE"),
            "canberra-post",
            Some("canberra"),
        ),
        area(
            "vanuatu",
            "VANUATU - CANBERRA PE",
            Some("CANBERRA PE"),
            "canberra-post",
            Some("canberra"),
        ),
        area(
            "thailand",
            "THAILAND - BANGKOK PE",
            Some("BANGKOK PE"),
            "bangkok-post",
            Some("bangkok"),
        ),
    ]
}

fn label(
    post_option: Option<&str>,
    area_id: Option<&str>,
    areas: &[PostLabelArea],
) -> Option<String> {
    application_post_label(EVENT, post_option, area_id, areas)
}

#[test]
fn the_post_option_names_the_post_whatever_area_the_voter_is_in() {
    let areas = posts();
    assert_eq!(
        application_post(Some("Canberra PE"), Some("vanuatu"), &areas),
        ApplicationPost::PostOption("canberra-post".to_string())
    );
    assert_eq!(
        label(Some("Canberra PE"), Some("vanuatu"), &areas).as_deref(),
        Some("canberra")
    );
    assert_eq!(
        label(Some(" bangkok pe "), None, &areas).as_deref(),
        Some("bangkok")
    );
}

#[test]
fn an_option_contained_in_area_descriptions_maps_like_the_enrollment_windows() {
    let areas = posts();
    assert_eq!(
        label(Some("Canberra"), None, &areas).as_deref(),
        Some("canberra")
    );
}

#[test]
fn the_post_option_decides_over_the_area() {
    let areas = posts();
    assert_eq!(
        application_post(Some("Bangkok PE"), Some("vanuatu"), &areas),
        ApplicationPost::PostOption("bangkok-post".to_string())
    );
}

#[test]
fn without_a_post_option_the_area_decides() {
    let areas = posts();
    assert_eq!(
        application_post(None, Some("vanuatu"), &areas),
        ApplicationPost::Area("canberra-post".to_string())
    );
    assert_eq!(
        label(Some("  "), Some("thailand"), &areas).as_deref(),
        Some("bangkok")
    );
}

#[test]
fn an_option_of_no_post_falls_back_to_the_area() {
    let areas = posts();
    assert_eq!(
        application_post(Some("Lima PE"), Some("vanuatu"), &areas),
        ApplicationPost::Area("canberra-post".to_string())
    );
}

#[test]
fn an_option_of_several_posts_falls_back_to_the_area() {
    let mut areas = posts();
    areas.push(area(
        "new-zealand",
        "NEW ZEALAND - WELLINGTON PE",
        Some("CANBERRA PE"),
        "wellington-post",
        Some("wellington"),
    ));
    assert_eq!(
        application_post(Some("Canberra PE"), Some("thailand"), &areas),
        ApplicationPost::Area("bangkok-post".to_string())
    );
    assert_eq!(
        application_post(Some("Canberra PE"), None, &areas),
        ApplicationPost::NoPost
    );
}

#[test]
fn no_post_matches_and_the_application_gets_no_label() {
    let areas = posts();
    assert_eq!(
        application_post(Some("Lima PE"), None, &areas),
        ApplicationPost::NoPost
    );
    assert_eq!(label(Some("Lima PE"), None, &areas), None);
    assert_eq!(label(Some("Lima PE"), Some("peru"), &areas), None);
    assert_eq!(label(None, None, &areas), None);
    assert_eq!(label(Some("Canberra PE"), None, &[]), None);
}

#[test]
fn an_area_voting_in_several_posts_decides_nothing() {
    let mut areas = posts();
    areas.push(area(
        "vanuatu",
        "VANUATU - CANBERRA PE",
        Some("CANBERRA PE"),
        "bangkok-post",
        Some("bangkok"),
    ));
    assert_eq!(
        application_post(None, Some("vanuatu"), &areas),
        ApplicationPost::NoPost
    );
}

#[test]
fn a_post_without_a_permission_label_gives_none() {
    let areas = vec![
        area("a", "A - ROME PE", Some("ROME PE"), "rome-post", None),
        area(
            "b",
            "B - PARIS PE",
            Some("PARIS PE"),
            "paris-post",
            Some(" "),
        ),
    ];
    assert_eq!(
        application_post(Some("Rome PE"), None, &areas),
        ApplicationPost::PostOption("rome-post".to_string())
    );
    assert_eq!(label(Some("Rome PE"), None, &areas), None);
    assert_eq!(label(None, Some("b"), &areas), None);
}

#[test]
fn an_area_without_a_description_only_counts_for_the_area_fallback() {
    let areas = vec![area("a", "Rome PE", None, "rome-post", Some("rome"))];
    assert_eq!(
        application_post(Some("Rome PE"), None, &areas),
        ApplicationPost::NoPost
    );
    assert_eq!(
        label(Some("Rome PE"), Some("a"), &areas).as_deref(),
        Some("rome")
    );
}
