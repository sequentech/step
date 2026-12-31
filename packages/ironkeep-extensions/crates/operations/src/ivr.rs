// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the phone line has to ask before a login: `/realms/{realm}/ivr-config` tells it from the flow for logins without
//! pages.

use axum::{Json, Router, extract::State, routing::get};
use http::StatusCode;
use ironkeep::{
    ik_core::{
        Realm,
        flow::{Execution, Flow, Requirement},
        token::Interest,
    },
    ik_model::Map,
    ik_web::{Fault, InRealm, Web},
};
use serde::Serialize;

/// The role of the realm that the phone line needs.
const ROLE: &str = "ivr-config-read";
/// The client of the phone line. It may have a flow of its own.
const CLIENT: &str = "ivr-voting";
/// How clients name the flow for logins without pages.
const BINDING: &str = "direct_grant";
/// Between the values of one setting, for an authenticator that asks for more than one thing.
const SEPARATOR: &str = "##";
/// How many digits something has if the settings do not say.
const DIGITS: &str = "10";

/// Something to ask for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Step {
    field: String,
    max_digits: i32,
    kind: String,
    /// The field of the request for a token.
    maps_to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_key: Option<String>,
}

#[derive(Serialize)]
struct Answer {
    steps: Vec<Step>,
}

/// Why nobody can log in by phone: the settings of the realm have a gap.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum Gap {
    #[error("There are no viable auth steps for IVR.")]
    NoSteps,
    #[error("Unknown IVR authenticator '{0}' has no AuthenticatorConfig, cannot derive IVR auth step")]
    NoSettings(String),
    #[error("AuthenticatorConfig for '{0}' is missing required IVR keys (field, maps_to, kind)")]
    MissingKeys(String),
    #[error(
        "AuthenticatorConfig for '{0}' has mismatched ##-separated value counts across \
         field/max_digits/kind/maps_to/prompt_key"
    )]
    Counts(String),
    #[error("AuthenticatorConfig for '{0}' has non-numeric max_digits")]
    NoNumber(String),
}

pub fn routes() -> Router<Web> {
    // A slash at the end means nothing to the server.
    Router::new().route("/realms/{realm}/ivr-config", get(ask))
}

async fn ask(State(web): State<Web>, InRealm { realm, call }: InRealm) -> Result<Json<Answer>, Fault> {
    let nobody = || Fault::new(StatusCode::UNAUTHORIZED, "invalid_token", "A valid access token is needed");
    let token = call.bearer().ok_or_else(nobody)?;
    let holder = web.presented(&realm, &call, token, Interest::Roles).await.map_err(|_| nobody())?;
    if !holder.token.has_role(None, ROLE) {
        return Err(Fault::new(StatusCode::FORBIDDEN, "access_denied", "The token does not have the role for this"));
    }
    let client = web.client(&realm, CLIENT).await?;
    let own = client.as_ref().and_then(|client| client.rep.authentication_flow_binding_overrides.as_ref());
    let own = own.and_then(|flows| flows.get(BINDING)).filter(|id| !id.is_empty());
    let flow = flow(&realm, own.map(String::as_str)).ok_or(Gap::NoSteps);
    let steps = flow.and_then(|flow| steps(flow, |id| realm.authenticator_config(id)));
    let gap = |gap: Gap| {
        tracing::warn!(realm = realm.name, error = %gap, "the phone line cannot know what to ask for");
        Fault::new(StatusCode::INTERNAL_SERVER_ERROR, "server_error", gap.to_string())
    };
    Ok(Json(Answer { steps: steps.map_err(gap)? }))
}

/// The flow of the client if there is one with that id, else that of the realm.
fn flow<'a>(realm: &'a Realm, own: Option<&str>) -> Option<&'a Flow> {
    let found = own.map(|id| (id, realm.flow(id)));
    match found {
        Some((_, Some(flow))) => return Some(flow),
        Some((id, None)) => tracing::warn!(realm = realm.name, flow = id, "the flow of the phone line is gone"),
        None => {}
    }
    realm.flow_by_alias(realm.rep.direct_grant_flow.as_deref()?)
}

/// Only what everybody has to answer: other flows inside of this one are for those who log in elsewhere.
fn steps<'a>(flow: &Flow, settings: impl Fn(&str) -> Option<&'a Map<String>>) -> Result<Vec<Step>, Gap> {
    let mut steps = Vec::new();
    for execution in &flow.executions {
        let is_asked = matches!(execution.requirement, Requirement::Required | Requirement::Conditional);
        if is_asked && execution.flow.is_none() {
            let config = execution.config.as_deref().and_then(&settings);
            steps.extend(steps_of(execution, config)?);
        }
    }
    if steps.is_empty() { Err(Gap::NoSteps) } else { Ok(steps) }
}

fn steps_of(execution: &Execution, settings: Option<&Map<String>>) -> Result<Vec<Step>, Gap> {
    let name = execution.authenticator.as_deref().unwrap_or_default();
    let usual = |field: &str, kind: &str, maps_to: &str| {
        let [field, kind, maps_to] = [field, kind, maps_to].map(str::to_owned);
        Ok(vec![Step { field, max_digits: 8, kind, maps_to, prompt_key: None }])
    };
    match name {
        "direct-grant-validate-username" => return usual("voter_id", "identifier", "username"),
        "direct-grant-validate-password" => return usual("pin", "secret", "password"),
        _ => {}
    }
    let settings = settings.ok_or_else(|| Gap::NoSettings(name.to_owned()))?;
    let values = |key: &str| settings.get(key).map(|text| split(text));
    let (Some(fields), Some(targets), Some(kinds)) = (values("field"), values("maps_to"), values("kind")) else {
        return Err(Gap::MissingKeys(name.to_owned()));
    };
    let digits = values("max_digits").unwrap_or_else(|| vec![DIGITS]);
    let prompts =
        values("prompt_key").map_or_else(|| vec![None; fields.len()], |keys| keys.into_iter().map(Some).collect());
    if [targets.len(), kinds.len(), digits.len(), prompts.len()].iter().any(|count| *count != fields.len()) {
        return Err(Gap::Counts(name.to_owned()));
    }
    let each = fields.into_iter().zip(targets).zip(kinds).zip(digits).zip(prompts);
    let step = |((((field, maps_to), kind), digits), prompt): ((((&str, &str), &str), &str), Option<&str>)| {
        let max_digits = digits.parse().map_err(|_| Gap::NoNumber(name.to_owned()))?;
        let [field, kind, maps_to] = [field, kind, maps_to].map(str::to_owned);
        Ok(Step { field, max_digits, kind, maps_to, prompt_key: prompt.map(str::to_owned) })
    };
    each.map(step).collect()
}

/// Empty values at the end do not count, but a text without any value is one empty value.
fn split(text: &str) -> Vec<&str> {
    let mut values: Vec<_> = text.split(SEPARATOR).collect();
    while values.len() > 1 && values.last().is_some_and(|value| value.is_empty()) {
        values.pop();
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn execution(authenticator: &str, requirement: Requirement, config: Option<&str>) -> Execution {
        let (authenticator, config) = (Some(authenticator.to_owned()), config.map(str::to_owned));
        Execution { authenticator, requirement, config, ..Execution::default() }
    }

    /// The steps for one authenticator with these settings.
    fn derived(settings: Option<Value>) -> Result<Value, Gap> {
        let settings: Option<Map<String>> = settings.map(|settings| serde_json::from_value(settings).unwrap());
        let config = settings.as_ref().map(|_| "c");
        let flow = Flow { executions: vec![execution("custom", Requirement::Required, config)], ..Flow::default() };
        steps(&flow, |id| settings.as_ref().filter(|_| id == "c")).map(|steps| json!(steps))
    }

    #[test]
    fn settings_say_what_to_ask() {
        let one = json!({ "field": "dob", "max_digits": "6", "kind": "secret", "maps_to": "dob", "prompt_key": "p" });
        let wanted =
            json!([{ "field": "dob", "max_digits": 6, "kind": "secret", "maps_to": "dob", "prompt_key": "p" }]);
        assert_eq!(derived(Some(one)), Ok(wanted));

        let bare = json!({ "field": "dob", "kind": "secret", "maps_to": "dob" });
        let wanted = json!([{ "field": "dob", "max_digits": 10, "kind": "secret", "maps_to": "dob" }]);
        assert_eq!(derived(Some(bare)), Ok(wanted));

        let two = json!({
            "field": "dob##pin", "max_digits": "8##6", "kind": "secret##secret", "maps_to": "dob##password",
            "prompt_key": "ask-dob##ask-pin",
        });
        let wanted = json!([
            { "field": "dob", "max_digits": 8, "kind": "secret", "maps_to": "dob", "prompt_key": "ask-dob" },
            { "field": "pin", "max_digits": 6, "kind": "secret", "maps_to": "password", "prompt_key": "ask-pin" },
        ]);
        assert_eq!(derived(Some(two)), Ok(wanted));
    }

    #[test]
    fn settings_with_gaps() {
        let name = || "custom".to_owned();
        assert_eq!(derived(None), Err(Gap::NoSettings(name())));
        assert_eq!(derived(Some(json!({ "field": "dob", "kind": "secret" }))), Err(Gap::MissingKeys(name())));
        let uneven = [
            json!({ "field": "a##b", "max_digits": "1##2", "kind": "secret", "maps_to": "a##b" }),
            json!({ "field": "a##b", "kind": "k##k", "maps_to": "a##b" }),
            json!({ "field": "a", "kind": "k", "maps_to": "a", "prompt_key": "p##q" }),
        ];
        for settings in uneven {
            assert_eq!(derived(Some(settings)), Err(Gap::Counts(name())));
        }
        let words = json!({ "field": "a", "max_digits": "ten", "kind": "k", "maps_to": "a" });
        assert_eq!(derived(Some(words)), Err(Gap::NoNumber(name())));
    }

    #[test]
    fn only_what_everybody_has_to_answer() {
        let nested = Execution {
            flow: Some("f".to_owned()),
            ..execution("direct-grant-validate-password", Requirement::Conditional, None)
        };
        let executions = vec![
            execution("direct-grant-validate-username", Requirement::Required, None),
            execution("direct-grant-validate-password", Requirement::Alternative, None),
            execution("no-settings", Requirement::Disabled, None),
            nested,
        ];
        let flow = Flow { executions, ..Flow::default() };
        let steps_of_flow = steps(&flow, |_| None).unwrap();
        assert_eq!(steps_of_flow.iter().map(|step| step.field.as_str()).collect::<Vec<_>>(), ["voter_id"]);
        assert_eq!(steps(&Flow::default(), |_| None), Err(Gap::NoSteps));
    }

    #[test]
    fn values_with_a_separator() {
        assert_eq!(split("a##b"), ["a", "b"]);
        assert_eq!(split("a####b##"), ["a", "", "b"]);
        assert_eq!(split(""), [""]);
    }
}
