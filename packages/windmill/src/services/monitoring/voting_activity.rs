// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The pseudonymous voting timeline: only scoped hourly counts leave the ballot box.

use super::producers::{series, vote_scopes, ElectionSet};
use super::projection::EventPlaces;
use crate::postgres::monitoring_config::EventRef;
use crate::services::electoral_log_board::get_event_databases;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use electoral_log::adapters::ballot_box_reads::FirstVoteScope;
use indexmap::IndexMap;
use sequent_core::election_config::companion::TEST_COPY_OF_ANNOTATION;
use sequent_core::monitoring::compute::{evaluate, event_days, QueryResult};
use sequent_core::monitoring::config::{
    DimensionMapping, DimensionOrigin, DynamicOptions, Param, ScopeSettings, Settings, Widget,
};
use sequent_core::monitoring::payload::{Counts, Notice, ScopePayload};
use sequent_core::monitoring::problem::Report;
use sequent_core::monitoring::resolve::ResolvedQuery;
use sequent_core::monitoring::scope::ScopeKey;
use sequent_core::monitoring::sources::{DataSourceId, Measure, QueryTemplate, TimeGrain};
use sequent_core::monitoring::voter::dimension_value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) type VoteHours = BTreeMap<DateTime<Utc>, u64>;
pub(super) type VoteActivity = BTreeMap<String, BTreeMap<String, VoteHours>>;

fn value(
    mapping: &DimensionMapping,
    post: &BTreeMap<String, String>,
    area: Option<&BTreeMap<String, String>>,
    on: NaiveDate,
) -> Option<String> {
    let raw = match mapping.origin()? {
        DimensionOrigin::ElectionAnnotation(key) => post.get(key),
        DimensionOrigin::AreaAnnotation(key) => area?.get(key),
        // A voter attribute is not a cast area, and a private cast records no IP country.
        DimensionOrigin::VoterAttribute(_) => None,
    }?;
    dimension_value(mapping, Some(raw), on)
}

/// Which filters depend on voter attributes rather than data on the cast.
pub(super) fn unavailable_filters(settings: &ScopeSettings) -> Vec<Notice> {
    let depends_on_voter = |mapping: &DimensionMapping| {
        !matches!(
            mapping.origin(),
            Some(DimensionOrigin::ElectionAnnotation(_) | DimensionOrigin::AreaAnnotation(_))
        )
    };
    [
        depends_on_voter(&settings.country).then_some(Notice::VotingActivityUnavailableForCountry),
        depends_on_voter(&settings.region).then_some(Notice::VotingActivityUnavailableForRegion),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn applies_in_scope(scope: &ScopeKey, notice: Notice) -> bool {
    match notice {
        Notice::VotingActivityUnavailableForCountry => scope.country.is_some(),
        Notice::VotingActivityUnavailableForRegion => scope.region.is_some(),
        _ => false,
    }
}

type ScopeMembers = BTreeMap<(String, String), BTreeSet<(Uuid, Option<Uuid>)>>;

fn scope_members(
    places: &EventPlaces,
    sets: &[ElectionSet],
    settings: &ScopeSettings,
    on: NaiveDate,
) -> ScopeMembers {
    let mut members = BTreeMap::new();
    let uses_area = [&settings.region, &settings.country]
        .iter()
        .any(|mapping| matches!(mapping.origin(), Some(DimensionOrigin::AreaAnnotation(_))));
    let mut areas = BTreeMap::<Uuid, Vec<_>>::new();
    if uses_area {
        for (area, (annotations, elections)) in &places.areas {
            for election in elections {
                areas
                    .entry(*election)
                    .or_default()
                    .push((*area, annotations));
            }
        }
    }
    for set in sets {
        for election in &set.elections {
            let Some(post) = places.elections.get(election) else {
                continue;
            };
            if post
                .get(TEST_COPY_OF_ANNOTATION)
                .is_some_and(|id| !id.trim().is_empty())
            {
                continue;
            }
            let scopes = |area| {
                let region = value(&settings.region, post, area, on);
                let country = value(&settings.country, post, area, on);
                vote_scopes(*election, region.as_deref(), country.as_deref())
            };
            let broad = scopes(None);
            for scope in &broad {
                members
                    .entry((set.key.clone(), scope.clone()))
                    .or_insert_with(BTreeSet::new)
                    .insert((*election, None));
            }
            for (id, annotations) in areas.get(election).into_iter().flatten() {
                for scope in scopes(Some(annotations)) {
                    if !broad.contains(&scope) {
                        members
                            .entry((set.key.clone(), scope))
                            .or_insert_with(BTreeSet::new)
                            .insert((*election, Some(*id)));
                    }
                }
            }
        }
    }
    members
}

pub(super) async fn private_vote_activity(
    event: EventRef,
    places: &EventPlaces,
    sets: &[ElectionSet],
    settings: &ScopeSettings,
    zone: Tz,
    on: NaiveDate,
) -> Result<VoteActivity> {
    let scopes = scope_members(places, sets, settings, on);
    if scopes.is_empty() {
        return Ok(BTreeMap::new());
    }
    let databases = get_event_databases().await?;
    let id = event.election_event_id.to_string();
    let Some(entry) = databases.event(&id).await? else {
        return Ok(BTreeMap::new());
    };
    ensure!(
        entry.tenant_id == event.tenant_id.to_string(),
        "The monitoring event's ballot box belongs to a different tenant"
    );
    let mut keys = Vec::with_capacity(scopes.len());
    let mut members = Vec::new();
    for ((set, key), entries) in scopes {
        let scope = i32::try_from(keys.len()).context("Too many voting activity scopes")?;
        keys.push((set, key));
        members.extend(
            entries
                .into_iter()
                .map(|(election_id, area_id)| FirstVoteScope {
                    scope,
                    election_id,
                    area_id,
                }),
        );
    }
    let rows = databases
        .store(&id)
        .await?
        .private_first_vote_hours(event.election_event_id, zone.name(), &members)
        .await?;
    let mut result = VoteActivity::new();
    for row in rows {
        let (set, scope) = keys
            .get(usize::try_from(row.scope)?)
            .context("The ballot box returned a scope the monitoring pass did not ask for")?;
        result
            .entry(set.clone())
            .or_default()
            .entry(scope.clone())
            .or_default()
            .insert(row.start, u64::try_from(row.voters)?);
    }
    Ok(result)
}

fn parse_day(value: &str) -> Option<NaiveDate> {
    let day = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (day.to_string() == value).then_some(day)
}

/// The dashboard can offer a day with nothing in this chart's narrower scope.
/// Accept its calendar date without treating another scope's counts as evidence.
pub fn scoped_days<'a>(
    widget: &Widget,
    payload: &ScopePayload,
    picks: impl IntoIterator<Item = &'a IndexMap<String, String>>,
) -> Vec<String> {
    let mut days = event_days(payload);
    if payload.private_voting_time_zone.is_some() && widget.named_queries().values().any(|query| {
        query.template == QueryTemplate::Timeseries
            && matches!(&query.measures, Some(Param::Literal(measures)) if measures.contains(&Measure::Voted))
    }) {
        for values in picks {
            for (name, value) in values {
                if widget.selectors.get(name).is_some_and(|selector| selector.options_from == Some(DynamicOptions::EventDays))
                    && parse_day(value).is_some() && !days.contains(value)
                {
                    days.push(value.clone());
                }
            }
        }
        days.sort();
    }
    days
}

/// Show an empty selected day as zero first votes, carrying in prior votes
/// from precisely the same scope. Leave the normal evaluator's arithmetic
/// and all other queries alone.
pub fn evaluate_scoped(
    source: DataSourceId,
    query: &ResolvedQuery,
    payload: &ScopePayload,
    settings: Option<&Settings>,
) -> Result<QueryResult, Report> {
    if query.template == QueryTemplate::Timeseries
        && query.grain == Some(TimeGrain::Hour)
        && query.measures.contains(&Measure::Voted)
        && !payload
            .notices
            .iter()
            .any(Notice::private_vote_timing_unavailable)
    {
        if let (Some(day), Some(zone)) = (
            query.day.as_deref().and_then(parse_day),
            payload
                .private_voting_time_zone
                .as_deref()
                .and_then(|zone| zone.parse::<Tz>().ok()),
        ) {
            let day_key = day.to_string();
            if !payload.series.iter().any(|bucket| bucket.day == day_key) {
                // Midnight can be skipped on a clock change.
                let first_hour = (0..24).find_map(|hour| {
                    zone.from_local_datetime(&day.and_hms_opt(hour, 0, 0)?)
                        .earliest()
                });
                if let Some(first_hour) = first_hour {
                    let hours = BTreeMap::from([(first_hour.with_timezone(&Utc), Counts::new())]);
                    let mut shown = payload.clone();
                    let index = shown.series.partition_point(|bucket| bucket.day < day_key);
                    shown.series.splice(
                        index..index,
                        series(zone, &hours, source.spec().series_measures),
                    );
                    return evaluate(source, query, &shown, settings);
                }
            }
        }
    }
    evaluate(source, query, payload, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::monitoring::presets;

    #[test]
    fn country_is_not_inferred_and_annotations_are_scoped_to_the_ballot_area() {
        let ids: Vec<_> = (1..=6).map(Uuid::from_u128).collect();
        let (a, b, ert, canberra_area, tokyo_area, unbound_area) =
            (ids[0], ids[1], ids[2], ids[3], ids[4], ids[5]);
        let preset = presets::load("comelec").unwrap().unwrap();
        let mut settings = preset.set.settings.unwrap().scope;
        let places = EventPlaces {
            elections: [
                (
                    a,
                    [("miru:geographical-region".into(), "Oceania".into())].into(),
                ),
                (
                    b,
                    [("miru:geographical-region".into(), "Asia".into())].into(),
                ),
                (
                    ert,
                    [(TEST_COPY_OF_ANNOTATION.into(), "original".into())].into(),
                ),
            ]
            .into(),
            areas: [
                (
                    canberra_area,
                    ([("country".into(), "Vanuatu".into())].into(), vec![a]),
                ),
                (
                    tokyo_area,
                    ([("country".into(), "Japan".into())].into(), vec![b]),
                ),
                (
                    unbound_area,
                    ([("country".into(), "Never".into())].into(), vec![]),
                ),
            ]
            .into(),
        };
        let sets = [
            ElectionSet {
                key: "full".into(),
                elections: [a, b, ert].into(),
            },
            ElectionSet {
                key: "restricted".into(),
                elections: [a, ert].into(),
            },
        ];
        let on = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let scoped = scope_members(&places, &sets, &settings, on);
        assert_eq!(
            scoped[&("full".into(), "event".into())],
            [(a, None), (b, None)].into()
        );
        assert!(!scoped.keys().any(|(_, key)| key.contains("country")));
        assert!(!scoped.contains_key(&("restricted".into(), "region=Asia".into())));
        settings.country.voter_attribute = None;
        settings.country.area_annotation = Some("country".into());
        let scoped = scope_members(&places, &sets, &settings, on);
        assert_eq!(
            scoped[&("full".into(), "region=Oceania&country=Vanuatu".into())],
            [(a, Some(canberra_area))].into()
        );
        assert_eq!(
            scoped[&("restricted".into(), format!("post={a}&country=Vanuatu"))],
            [(a, Some(canberra_area))].into()
        );
        assert!(!scoped.contains_key(&("restricted".into(), "country=Japan".into())));
        assert!(!scoped.contains_key(&("full".into(), "country=Never".into())));
    }
}
