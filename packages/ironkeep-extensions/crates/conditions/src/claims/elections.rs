// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `authorized-elections-oidc-usermodel-attribute-mapper`: the ids of the elections that a voter may vote in, and the one
//! of the election event. Only the platform knows the elections.

use super::{
    array,
    platform::{Areas, Names, PLATFORM},
    values,
};
use crate::settings::is_on;
use futures_util::future::{BoxFuture, join};
use ironkeep::{
    ik_core::{
        App, Realm,
        extend::ClaimMapper,
        mapper::{Claims, Context, Target, attribute_values, put},
    },
    ik_model::Map,
    ik_store::UserRow,
};
use sequent_common::realm_name::EventRealm;
use serde_json::{Value, json};

pub(crate) struct AuthorizedElections;

/// The attribute with the area of a voter.
const AREA: &str = "area-id";
/// Whether the claim is a list, and not the text of an array.
const IS_LIST: &str = "use.array.attrs";
/// Where Hasura looks for all that it needs, and the event in there.
const HASURA: &str = "https://hasura.io/jwt/claims";
const EVENT: &str = "x-hasura-election-event-id";

impl ClaimMapper for AuthorizedElections {
    fn id(&self) -> &'static str {
        "authorized-elections-oidc-usermodel-attribute-mapper"
    }

    fn needs_groups(&self) -> bool {
        true
    }

    fn prepare<'a>(&'a self, app: &'a App, realm: &'a Realm, user: &'a UserRow) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if EventRealm::parse(&realm.name).is_none() {
                return;
            }
            let areas = async {
                if area(user).is_some() {
                    PLATFORM.read_areas(app, &realm.name).await;
                }
            };
            join(PLATFORM.read_elections(app, &realm.name), areas).await;
        })
    }

    fn apply(&self, settings: &Map<String>, _: Target, context: &Context<'_>, claims: &mut Claims) {
        let Some(realm) = EventRealm::parse(&context.realm.name) else { return };
        // Without them there is no claim, and nobody can vote until the platform answers.
        let Some(names) = PLATFORM.elections(&context.realm.name) else { return };
        let areas = PLATFORM.areas(&context.realm.name);
        let ids = authorized(&names, areas.as_deref(), &values(settings, context), area(context.user).as_deref());
        if !is_on(settings.get(IS_LIST).map(String::as_str)) {
            put(settings, claims, Value::String(array(&ids)));
        } else if !ids.is_empty() {
            put(settings, claims, json!(ids));
        }
        name_event(claims, realm.event);
    }
}

/// The first area of a voter that is not blank.
fn area(user: &UserRow) -> Option<String> {
    attribute_values(user, AREA).into_iter().find(|area| !area.trim().is_empty())
}

/// The ids of the elections of a voter: those that the attribute names, else those of the area, else all of the event.
/// Blank values name nothing. There can be repetitions, one for each contest of the area.
fn authorized(names: &Names, areas: Option<&Areas>, named: &[String], area: Option<&str>) -> Vec<String> {
    let mut named = named.iter().filter(|name| !name.trim().is_empty()).peekable();
    if named.peek().is_some() {
        return named.filter_map(|name| names.get(name)).cloned().collect();
    }
    match area.and_then(|area| areas?.get(area)) {
        Some(ids) => ids.iter().filter(|id| names.values().any(|known| known == *id)).cloned().collect(),
        // An area without elections, or one that nobody knows, keeps nobody from voting.
        None => names.values().cloned().collect(),
    }
}

/// Puts the event next to what other mappers have put there.
fn name_event(claims: &mut Claims, event: &str) {
    let place = claims.entry(HASURA).or_insert(Value::Null);
    if !place.is_object() {
        *place = json!({});
    }
    if let Some(all) = place.as_object_mut() {
        all.insert(EVENT.to_owned(), json!(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voters_get_their_elections() {
        let text = |text: &str| text.to_owned();
        // The third one has no name of its own.
        let names = [("first", "election-1"), ("second", "election-2"), ("election-3", "election-3")];
        let names: Names = names.map(|(name, id)| (text(name), text(id))).into();
        let areas = [
            ("area-1", vec!["election-1"]),
            ("area-2", vec!["election-1", "election-2", "election-1"]),
            ("area-3", vec!["gone"]),
        ];
        let areas: Areas = areas.map(|(area, ids)| (text(area), ids.into_iter().map(text).collect())).into();
        let all = vec!["election-3", "election-1", "election-2"];
        for (named, area, expected) in [
            (vec![], None, all.clone()),
            (vec![], Some("area-1"), vec!["election-1"]),
            (vec![], Some("area-2"), vec!["election-1", "election-2", "election-1"]),
            (vec![], Some("area-3"), vec![]),
            (vec![], Some("nowhere"), all.clone()),
            // Those that have a name of their own are known by that alone.
            (vec!["second"], Some("area-1"), vec!["election-2"]),
            (vec!["election-2"], Some("area-1"), vec![]),
            (vec!["election-3", " ", "unknown"], Some("area-1"), vec!["election-3"]),
            (vec!["", "\t "], Some("area-1"), vec!["election-1"]),
            (vec![""], None, all.clone()),
        ] {
            let list: Vec<_> = named.iter().map(|&name| text(name)).collect();
            assert_eq!(authorized(&names, Some(&areas), &list, area), expected, "{named:?} {area:?}");
        }
        assert_eq!(authorized(&names, None, &[], Some("area-1")), all, "the areas are not known");
    }

    #[test]
    fn the_event_joins_the_other_claims_for_hasura() {
        for (before, after) in [
            (json!({}), json!({HASURA: {EVENT: "150017"}})),
            (json!({HASURA: {"a": ["b"]}}), json!({HASURA: {"a": ["b"], EVENT: "150017"}})),
            (json!({HASURA: "text"}), json!({HASURA: {EVENT: "150017"}})),
        ] {
            let Value::Object(mut claims) = before else { panic!() };
            name_event(&mut claims, "150017");
            assert_eq!(Value::Object(claims), after);
        }
    }
}
