// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The Post an enrollment application belongs to. The application carries
//! the permission label of that Post (`post_scope::post_label`: the label
//! its elections share, or `<LABEL>` when its TEST election is labelled
//! `<LABEL>-TEST`), so the Post's reviewers find it in Approvals.

use crate::postgres::application::get_post_label_areas;
use crate::services::enrollment_windows::{post_elections, PostArea, PostMatch};
use crate::services::post_scope::post_label;
use anyhow::Result;
use deadpool_postgres::Transaction;
use std::collections::BTreeSet;
use tracing::{instrument, warn};

/// An area of the election event and an election it votes in, with that
/// election's permission label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostLabelArea {
    pub area_id: String,
    pub name: String,
    pub description: Option<String>,
    pub election_id: String,
    pub permission_label: Option<String>,
}

/// The Post (its elections) an application belongs to, and what decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicationPost {
    /// The Post the application's `embassy` option maps to.
    PostOption(BTreeSet<String>),
    /// The one Post the application's area votes in.
    Area(BTreeSet<String>),
    /// Neither gives exactly one Post.
    NoPost,
}

impl ApplicationPost {
    /// The elections of the Post; none without a Post.
    pub fn election_ids(&self) -> Option<&BTreeSet<String>> {
        match self {
            ApplicationPost::PostOption(election_ids) | ApplicationPost::Area(election_ids) => {
                Some(election_ids)
            }
            ApplicationPost::NoPost => None,
        }
    }
}

/// The Post of an application that recorded `post_option` (its `embassy`
/// value) and `area_id`. The option maps to a Post by the rule the enrollment
/// windows use (`enrollment_windows::post_elections`), so an option names
/// the Post that serves it even when the voter's own area is elsewhere.
/// Without an option that maps to exactly one Post, the area decides when
/// the elections it votes in are one Post.
pub fn application_post(
    post_option: Option<&str>,
    area_id: Option<&str>,
    areas: &[PostLabelArea],
) -> ApplicationPost {
    let option = post_option
        .map(str::trim)
        .filter(|option| !option.is_empty());
    if let Some(option) = option {
        let post_areas: Vec<PostArea> = areas
            .iter()
            .filter_map(|area| {
                Some(PostArea {
                    name: area.name.clone(),
                    description: area.description.clone()?,
                    election_id: area.election_id.clone(),
                    permission_label: area.permission_label.clone(),
                })
            })
            .collect();
        if let Some(PostMatch::Post(election_ids)) =
            post_elections(&[option.to_string()], &post_areas)
                .into_values()
                .next()
        {
            return ApplicationPost::PostOption(election_ids);
        }
    }

    let Some(area_id) = area_id else {
        return ApplicationPost::NoPost;
    };
    let of_area: Vec<&PostLabelArea> = areas
        .iter()
        .filter(|area| area.area_id == area_id)
        .collect();
    let elections: BTreeSet<String> = of_area
        .iter()
        .map(|area| area.election_id.clone())
        .collect();
    let one_post = post_label(of_area.iter().map(|area| area.permission_label.as_deref())).is_ok();
    if elections.is_empty() || !one_post {
        return ApplicationPost::NoPost;
    }
    ApplicationPost::Area(elections)
}

/// The permission label of the application's Post (`application_post`).
/// `None` when it has no Post or the Post's election has no label: the
/// application is then event-wide, listed in the event's Approvals but in no
/// Post's.
pub fn application_post_label(
    election_event_id: &str,
    post_option: Option<&str>,
    area_id: Option<&str>,
    areas: &[PostLabelArea],
) -> Option<String> {
    let post = application_post(post_option, area_id, areas);
    let label = post.election_ids().and_then(|election_ids| {
        // `application_post` only returns elections of one Post.
        post_label(
            areas
                .iter()
                .filter(|area| election_ids.contains(&area.election_id))
                .map(|area| area.permission_label.as_deref()),
        )
        .ok()
        .flatten()
    });
    if label.is_none() && (post_option.is_some() || area_id.is_some()) {
        warn!(
            "Event {election_event_id}: an application for Post option {post_option:?} and area \
             {area_id:?} gets no permission label ({post:?}), so no Post lists it in Approvals"
        );
    }
    label
}

/// `application_post_label` with the event's areas read from the database.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_application_post_label(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    post_option: Option<&str>,
    area_id: Option<&str>,
) -> Result<Option<String>> {
    let areas = get_post_label_areas(hasura_transaction, tenant_id, election_event_id).await?;
    Ok(application_post_label(
        election_event_id,
        post_option,
        area_id,
        &areas,
    ))
}

#[cfg(test)]
#[path = "application_post_tests.rs"]
mod application_post_tests;
