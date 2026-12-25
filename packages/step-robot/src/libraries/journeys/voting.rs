// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The voting portal's protocol: login, published files, encryption and
//! casting. Ported from `scripts/e2e/journeys/voting.py`, with the
//! administrator helpers of `bootstrap.py` the keywords use.

use std::time::Duration;

use serde_json::{json, Value as Json};

use super::client::{
    self, env, event_realm, http_get, tenant_id, Error, Hasura, Keycloak, StepCli,
};
use crate::exec::Ctx;
use crate::libraries::fixtures::repository_root;
use crate::libraries::process::{self, Deadline, NotFinished};
use crate::libraries::py;
use crate::libraries::settings::is_falsy;
use crate::library::Failure;

/// The GraphQL document the voting portal sends, read from its source.
///
/// # Errors
/// When the source cannot be read or holds no `gql` template.
pub fn portal_query(name: &str) -> Result<String, Failure> {
    let path = repository_root().join(format!("packages/voting-portal/src/queries/{name}.ts"));
    let source = std::fs::read_to_string(&path).map_err(|error| {
        client::named("FileNotFoundError", format!("{error}: {}", path.display()))
    })?;
    let after = source
        .split_once("gql`")
        .map(|(_, rest)| rest)
        .ok_or_else(|| client::named("IndexError", "list index out of range"))?;
    Ok(after
        .split('`')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string())
}

/// The English name a ballot style shows for a candidate.
pub fn candidate_name(candidate: &Json) -> Json {
    let truthy = |value: Option<&Json>| value.filter(|value| !is_falsy(value)).cloned();
    truthy(candidate.get("name"))
        .or_else(|| {
            truthy(
                candidate
                    .get("name_i18n")
                    .filter(|v| !is_falsy(v))
                    .and_then(|i| i.get("en")),
            )
        })
        .or_else(|| {
            candidate
                .get("presentation")
                .filter(|v| !is_falsy(v))
                .and_then(|p| p.get("i18n"))
                .filter(|v| !is_falsy(v))
                .and_then(|i| i.get("en"))
                .filter(|v| !is_falsy(v))
                .and_then(|e| e.get("name"))
                .cloned()
        })
        .unwrap_or(Json::Null)
}

/// One voter session per login, as a browser on the voting portal would have.
pub struct Portal {
    /// The election event.
    pub election_event_id: String,
    redirect_uri: String,
}

impl Portal {
    /// The portal of an election event.
    ///
    /// # Errors
    /// When `VOTING_PORTAL_URL` or the tenant is not set.
    pub fn new(election_event_id: &str) -> Result<Self, Failure> {
        let redirect_uri = format!(
            "{}/tenant/{}/event/{election_event_id}/login",
            env("VOTING_PORTAL_URL")?.trim_end_matches('/'),
            tenant_id()?
        );
        Ok(Self {
            election_event_id: election_event_id.to_string(),
            redirect_uri,
        })
    }

    /// Signs a voter in (username and password are the same) and waits for
    /// Hasura to accept the new realm's tokens.
    ///
    /// # Errors
    /// When the login fails or Hasura never accepts the token.
    pub fn login(&self, ctx: &mut Ctx<'_>, username: &str) -> Result<String, Failure> {
        let token = self.sign_in(username)?;
        let hasura = Hasura::with_token(&token, None);
        client::wait_until(
            ctx,
            "Hasura to load the new voter realm key",
            |_| {
                let result = hasura.execute("{ __typename }", Json::Null)?;
                match result
                    .get("errors")
                    .and_then(Json::as_array)
                    .filter(|errors| !errors.is_empty())
                {
                    Some(errors) => {
                        let invalid_jwt = errors.iter().all(|error| {
                            error.get("extensions").and_then(|e| e.get("code"))
                                == Some(&json!("invalid-jwt"))
                        });
                        if invalid_jwt {
                            Ok(None)
                        } else {
                            Err(Error::Fail(Failure::fail(py::dumps(&Json::Array(
                                errors.clone(),
                            )))))
                        }
                    }
                    None => Ok(Some(())),
                }
            },
            60,
            2.0,
        )?;
        Ok(token)
    }

    /// Signs a voter in (username and password are the same): their access token.
    ///
    /// # Errors
    /// When the login fails.
    pub fn sign_in(&self, username: &str) -> Result<String, Failure> {
        let tokens = Keycloak::browser_login(
            &event_realm(&self.election_event_id)?,
            "voting-portal",
            &self.redirect_uri,
            username,
            username,
            None,
        )?;
        Ok(py::str(py::at(&tokens, "access_token")?))
    }

    /// GetVoterStatus: the voter's ballot files and their own cast votes.
    ///
    /// OVCS answers the voter's ballots as `cast_votes` (get_voter_cast_votes);
    /// release 10.1 as `sequent_backend_cast_vote`. The query is the branch's own
    /// portal query, and both names hold the same rows whichever it answers.
    ///
    /// # Errors
    /// When Hasura refuses.
    pub fn status(&self, token: &str) -> Result<Json, Failure> {
        let mut status = Hasura::with_token(token, None).query(
            &portal_query("GetVoterStatus")?,
            json!({"electionEventId": self.election_event_id}),
        )?;
        if let Some(object) = status.as_object_mut() {
            if !object.contains_key("sequent_backend_cast_vote") {
                let votes = object
                    .get("cast_votes")
                    .filter(|v| !is_falsy(v))
                    .cloned()
                    .unwrap_or(json!([]));
                object.insert("sequent_backend_cast_vote".into(), votes);
            }
            if !object.contains_key("cast_votes") {
                let votes = object["sequent_backend_cast_vote"].clone();
                object.insert("cast_votes".into(), votes);
            }
        }
        Ok(status)
    }

    /// The exact signed EML text from the voter's published files, and the style wrapper.
    ///
    /// # Errors
    /// When the files cannot be fetched.
    pub fn ballot_eml(file: &Json) -> Result<(String, Json), Failure> {
        let urls = py::at(file, "urls")?;
        let event = http_get(&py::str(py::at(urls, "event_url")?))?;
        let style = http_get(&py::str(py::at(urls, "style_url")?))?;
        if event.status != 200 || style.status != 200 {
            return Err(Failure::fail(format!(
                "Ballot files answered {}/{}",
                event.status, style.status
            )));
        }
        let style = style.json()?;
        match style.get("ballot_eml_prefix") {
            None | Some(Json::Null) => Ok((py::str(py::at(&style, "ballot_eml")?), style)),
            Some(prefix) => {
                let event = event.json()?;
                let text = format!(
                    "{}{}{}",
                    py::str(prefix),
                    py::str(py::at(&event, "ballot_eml_presentation")?),
                    py::str(py::at(&style, "ballot_eml_suffix")?)
                );
                Ok((text, style))
            }
        }
    }

    /// The ballot style of a published file.
    ///
    /// # Errors
    /// See [`Portal::ballot_eml`].
    pub fn ballot_style(file: &Json) -> Result<(Json, Json), Failure> {
        let (text, wrapper) = Self::ballot_eml(file)?;
        let style = py::json_loads(&text)?;
        Ok((style, wrapper))
    }

    /// Encrypts per-contest selections (contest id to candidate names) with step-cli.
    ///
    /// # Errors
    /// Invalid selections, or step-cli failing.
    pub fn encrypt(
        ctx: &mut Ctx<'_>,
        cli: &StepCli,
        style: &Json,
        selections: &[(String, Vec<String>)],
    ) -> Result<Json, Failure> {
        let choices = Self::choices(style, selections)?;
        let finished = run_encrypt(ctx, cli, style, &choices, None)?;
        if finished.code != 0 {
            return Err(client::named(
                "CalledProcessError",
                process::called_process_error(
                    &process::command_line(&cli.binary, &encrypt_args(cli)),
                    finished.code,
                ),
            ));
        }
        let line = py::single(py::splitlines(finished.stdout.trim()))?;
        py::json_loads(line)
    }

    /// The portal's selections of a ballot: per contest of `style`, the
    /// candidate names `selections` marks.
    ///
    /// # Errors
    /// Invalid selections.
    pub fn choices(style: &Json, selections: &[(String, Vec<String>)]) -> Result<Json, Failure> {
        let mut choices = Vec::new();
        for contest in py::at(style, "contests")?.as_array().into_iter().flatten() {
            let id = py::str(py::at(contest, "id")?);
            let selected = selections
                .iter()
                .find(|(contest_id, _)| *contest_id == id)
                .map(|(_, names)| names.clone())
                .ok_or_else(|| py::key_error(&id))?;
            let candidates = py::at(contest, "candidates")?
                .as_array()
                .cloned()
                .unwrap_or_default();
            let names: Vec<Json> = candidates.iter().map(candidate_name).collect();
            let mut unique = selected.clone();
            unique.sort();
            unique.dedup();
            if selected.iter().any(|name| !names.contains(&json!(name)))
                || unique.len() != selected.len()
            {
                return Err(Failure::fail(format!(
                    "Invalid selections {} for ballot {}",
                    py::repr(&json!(selected)),
                    py::repr(&Json::Array(names))
                )));
            }
            let choice_rows: Vec<Json> = candidates
                .iter()
                .zip(&names)
                .map(|(candidate, name)| {
                    json!({
                        "id": candidate.get("id").cloned().unwrap_or(Json::Null),
                        "selected": if selected.iter().any(|s| json!(s) == *name) { 0 } else { -1 },
                        "write_in_text": null,
                    })
                })
                .collect();
            choices.push(json!({
                "contest_id": contest.get("id").cloned().unwrap_or(Json::Null),
                "is_explicit_invalid": false,
                "is_decline_to_vote": false,
                "is_blank_ballot": false,
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": choice_rows,
            }));
        }
        Ok(Json::Array(choices))
    }

    /// The single JSON line `step-cli load encrypt` printed.
    ///
    /// # Errors
    /// When it printed another number of lines or no JSON.
    pub fn encrypted(finished: &process::Finished) -> Result<Json, Failure> {
        let line = py::single(py::splitlines(finished.stdout.trim()))?;
        py::json_loads(line)
    }

    /// InsertCastVote as the portal sends it: the receipt and the errors.
    ///
    /// # Errors
    /// When Hasura cannot be reached.
    pub fn cast(token: &str, ballot: &Json) -> Result<(Option<Json>, Option<Json>), Failure> {
        let result = Hasura::with_token(token, None).execute(
            &portal_query("InsertCastVote")?,
            json!({
                "electionId": py::at(ballot, "electionId")?,
                "ballotId": py::at(ballot, "ballotId")?,
                "content": py::at(ballot, "content")?,
            }),
        )?;
        let receipt = result
            .get("data")
            .filter(|data| !is_falsy(data))
            .and_then(|data| data.get("insert_cast_vote"))
            .filter(|receipt| !receipt.is_null())
            .cloned();
        let errors = result
            .get("errors")
            .filter(|errors| !errors.is_null())
            .cloned();
        Ok((receipt, errors))
    }
}

fn encrypt_args(cli: &StepCli) -> Vec<String> {
    vec![
        "load".to_string(),
        "encrypt".to_string(),
        cli.directory
            .join("style.json")
            .to_string_lossy()
            .into_owned(),
        cli.directory
            .join("choices.json")
            .to_string_lossy()
            .into_owned(),
        "1".to_string(),
    ]
}

/// Runs `step-cli load encrypt` on a style and the portal's selections, as the
/// voting portal's batch path does; the caller judges the exit code.
///
/// # Errors
/// When the files cannot be written or step-cli cannot run.
pub fn run_encrypt(
    ctx: &mut Ctx<'_>,
    cli: &StepCli,
    style: &Json,
    selections: &Json,
    timeout: Option<u64>,
) -> Result<process::Finished, Failure> {
    std::fs::write(cli.directory.join("style.json"), py::dumps(style))
        .map_err(|error| client::named("OSError", error))?;
    std::fs::write(cli.directory.join("choices.json"), py::dumps(selections))
        .map_err(|error| client::named("OSError", error))?;
    let home = cli.directory.to_string_lossy().into_owned();
    match process::run(
        ctx,
        &cli.binary,
        &encrypt_args(cli),
        Duration::from_secs(timeout.unwrap_or(24 * 3600)),
        None,
        &[("HOME", &home)],
    ) {
        Ok(finished) => Ok(finished),
        Err(NotFinished::TimedOut(_)) => {
            ctx.check_timeout()?;
            Err(client::named(
                "TimeoutExpired",
                process::timeout_expired(
                    &process::command_line(&cli.binary, &encrypt_args(cli)),
                    timeout.unwrap_or(24 * 3600),
                ),
            ))
        }
        Err(NotFinished::Spawn(error)) => Err(client::named("OSError", error)),
    }
}

/// An administrator token from the API key client, the one step-cli uses.
///
/// # Errors
/// When the grant fails.
pub fn admin_token() -> Result<String, Failure> {
    let body = Keycloak::grant(
        &client::tenant_realm()?,
        "api-key-client",
        &env("ADMIN_USERNAME")?,
        &env("ADMIN_PASSWORD")?,
        Some(&env("API_KEY_CLIENT_SECRET")?),
    )?;
    Ok(py::str(py::at(&body, "access_token")?))
}

/// Points a step-cli session at this stack as the administrator.
///
/// # Errors
/// When step-cli fails.
pub fn configure_step_cli<D: Deadline + ?Sized>(ctx: &mut D, cli: &StepCli) -> Result<(), Failure> {
    let (tenant, hasura, keycloak) = (tenant_id()?, env("HASURA_ENDPOINT")?, env("KEYCLOAK_URL")?);
    let (user, password, secret) = (
        env("ADMIN_USERNAME")?,
        env("ADMIN_PASSWORD")?,
        env("API_KEY_CLIENT_SECRET")?,
    );
    cli.step(
        ctx,
        &[
            "config",
            "--tenant-id",
            &tenant,
            "--endpoint-url",
            &hasura,
            "--keycloak-url",
            &keycloak,
            "--keycloak-user",
            &user,
            "--keycloak-password",
            &password,
            "--keycloak-client-id",
            "api-key-client",
            "--keycloak-client-secret",
            &secret,
        ],
    )?;
    Ok(())
}

/// The authenticator config of the tenant browser flow's email OTP step.
///
/// # Errors
/// When the flow has no such step.
pub fn email_otp_config(keycloak: &mut Keycloak) -> Result<Json, Failure> {
    let realm = client::tenant_realm()?;
    let flow = py::str(py::at(
        &keycloak.admin("GET", &realm, None, &[200])?,
        "browserFlow",
    )?);
    let executions = keycloak.admin(
        "GET",
        &format!(
            "{realm}/authentication/flows/{}/executions",
            flow.replace(' ', "%20")
        ),
        None,
        &[200],
    )?;
    let mut in_email_subflow = false;
    for execution in executions.as_array().into_iter().flatten() {
        if execution
            .get("authenticationFlow")
            .is_some_and(|v| !is_falsy(v))
        {
            in_email_subflow =
                execution.get("displayName") == Some(&json!("Email Message OTP Subflow"));
        } else if in_email_subflow
            && execution.get("providerId") == Some(&json!("message-otp-authenticator"))
        {
            let config = py::str(py::at(execution, "authenticationConfig")?);
            return Ok(keycloak.admin(
                "GET",
                &format!("{realm}/authentication/config/{config}"),
                None,
                &[200],
            )?);
        }
    }
    Err(Failure::fail(format!(
        "No email OTP step in the {flow} flow"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{in_child, FakeHttp};

    /// From `RuntimeClientTests.test_the_voter_status_names_the_ballots_as_both_releases_do`
    /// in common/test_battery_election.py: OVCS answers the voter's ballots as
    /// `cast_votes`, release 10.1 as `sequent_backend_cast_vote`; both names hold them.
    #[test]
    fn the_voter_status_names_the_ballots_as_both_releases_do() {
        if !in_child(
            module_path!(),
            "the_voter_status_names_the_ballots_as_both_releases_do",
            &[],
        ) {
            return;
        }
        let rows = json!([{"id": "v", "election_id": "e1", "status": "valid"}]);
        for name in ["cast_votes", "sequent_backend_cast_vote"] {
            let answer = json!({"data": {name: rows}}).to_string();
            let http =
                FakeHttp::serve(move |_: &crate::test_support::Request| (200, answer.clone()));
            http.point_the_stack_here();
            let status = Portal::new("event").unwrap().status("token").unwrap();
            assert_eq!(status["sequent_backend_cast_vote"], rows, "{name}");
            assert_eq!(status["cast_votes"], rows, "{name}");
            let request = &http.requests()[0];
            assert_eq!(request.header("Authorization"), Some("Bearer token"));
            assert_eq!(
                request.json()["variables"],
                json!({"electionEventId": "event"})
            );
        }
    }
}
