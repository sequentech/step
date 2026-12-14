// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::plurality_evidence::{Check, Failure, Observed};
use crate::{array, fixture, text, Driver, KEYCLOAK, PORTAL, S3};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use html5ever::tokenizer::{BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer};
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::HashSet,
    thread,
    time::{Duration, Instant},
};
use url::{form_urlencoded, Url};
use uuid::Uuid;

#[derive(Default)]
struct LoginForm(RefCell<Option<String>>);

impl TokenSink for LoginForm {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        if let Token::TagToken(tag) = token {
            if tag.kind == StartTag && tag.name.as_ref() == "form" {
                let attr = |key: &str| {
                    tag.attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == key)
                        .map(|a| a.value.as_ref())
                };
                if attr("id") == Some("kc-form-login") {
                    self.0.replace(attr("action").map(str::to_owned));
                }
            }
        }
        TokenSinkResult::Continue
    }
}

// Only the synthetic realm's standard username/password form is supported.
fn form_url(page: &str, realm: &str) -> Result<Url> {
    let input = BufferQueue::default();
    input.push_back(page.into());
    let parser = Tokenizer::new(LoginForm::default(), Default::default());
    let _ = parser.feed(&input);
    parser.end();
    let action = parser
        .sink
        .0
        .into_inner()
        .context("Missing Keycloak login form")?;
    let endpoint = Url::parse(KEYCLOAK)?;
    let action = endpoint.join(&action)?;
    ensure!(
        action.origin() == endpoint.origin()
            && action.path() == format!("/realms/{realm}/login-actions/authenticate"),
        "Unexpected login form target"
    );
    Ok(action)
}

fn authorization_code(callback: &str, redirect: &str, state: &str) -> Result<String> {
    let (returned, fragment) = callback.split_once('#').context("Missing OIDC fragment")?;
    ensure!(returned == redirect, "Unexpected login redirect");
    let params: Vec<_> = form_urlencoded::parse(fragment.as_bytes()).collect();
    let get = |name| -> Result<String> {
        let mut values = params.iter().filter(|(key, _)| key == name);
        let (_, value) = values.next().context("Missing OIDC parameter")?;
        ensure!(
            !value.is_empty() && values.next().is_none(),
            "Invalid OIDC parameter"
        );
        Ok(value.to_string())
    };
    ensure!(get("state")? == state, "OIDC state mismatch");
    get("code")
}

pub(super) fn query(source: &str) -> Result<&str> {
    let (_, doc) = source
        .split_once("gql\x60")
        .context("Missing portal query")?;
    Ok(doc
        .split_once('\x60')
        .context("Unterminated portal query")?
        .0)
}

impl Driver {
    pub(super) fn login(&self, user: &str) -> Result<String> {
        let endpoint = format!("{KEYCLOAK}/realms/{}/protocol/openid-connect", self.realm());
        let redirect = format!("{PORTAL}/tenant/{}/event/{}/login", self.tenant, self.event);
        let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = Uuid::new_v4().to_string();
        let nonce = Uuid::new_v4().to_string();
        let page = self
            .http
            .get(format!("{endpoint}/auth"))
            .query(&[
                ("client_id", "voting-portal"),
                ("redirect_uri", &redirect),
                ("response_type", "code"),
                ("response_mode", "fragment"),
                ("scope", "openid"),
                ("state", &state),
                ("nonce", &nonce),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
            .send()?
            .error_for_status()?;
        let cookies = page
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|v| Ok(v.to_str()?.split(';').next().unwrap().to_owned()))
            .collect::<Result<Vec<_>>>()?
            .join("; ");
        ensure!(!cookies.is_empty(), "Missing login session");
        let action = form_url(&page.text()?, &self.realm())?;
        let response = self
            .http
            .post(action)
            .header(COOKIE, cookies)
            .form(&[("username", user), ("password", user), ("credentialId", "")])
            .send()?;
        ensure!(
            matches!(response.status().as_u16(), 302 | 303),
            "Expected login redirect"
        );
        let code = authorization_code(
            response
                .headers()
                .get(LOCATION)
                .context("No callback")?
                .to_str()?,
            &redirect,
            &state,
        )?;
        let tokens: Value = self
            .http
            .post(format!("{endpoint}/token"))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", "voting-portal"),
                ("redirect_uri", &redirect),
                ("code_verifier", &verifier),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        let payload = text(&tokens["id_token"])?
            .split('.')
            .nth(1)
            .context("Missing token payload")?;
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload)?)?;
        ensure!(claims["nonce"] == nonce, "OIDC nonce mismatch");
        let token = text(&tokens["access_token"])?;
        // Only retry the idempotent realm-key probe, never the cast mutation.
        let start = Instant::now();
        loop {
            let probe = self.execute(Some(token), "{ __typename }", json!({}))?;
            if probe["data"]["__typename"].is_string() && probe["errors"].is_null() {
                return Ok(token.to_owned());
            }
            let errors = array(&probe["errors"])?;
            ensure!(
                !errors.is_empty()
                    && errors
                        .iter()
                        .all(|e| e["extensions"]["code"] == "invalid-jwt")
                    && start.elapsed() < Duration::from_secs(60),
                "Hasura did not accept the voter token"
            );
            thread::sleep(Duration::from_secs(2));
        }
    }

    pub(super) fn status(&self, token: &str) -> Result<Value> {
        let doc = query(include_str!(
            "../../../../packages/voting-portal/src/queries/GetVoterStatus.ts"
        ))?;
        self.query(Some(token), doc, json!({"electionEventId":self.event}))
    }

    pub(super) fn style(&self, file: &Value) -> Result<Value> {
        let fetch = |field: &str| -> Result<Value> {
            let url = Url::parse(text(&file["urls"][field])?)?;
            ensure!(
                url.origin() == Url::parse(S3)?.origin(),
                "Ballot file outside isolated MinIO"
            );
            let response = self.http.get(url).send()?;
            ensure!(response.status() == 200, "Could not load published files");
            Ok(response.json()?)
        };
        let event = fetch("event_url")?;
        let style = fetch("style_url")?;
        let eml = if style["ballot_eml_prefix"].is_null() {
            text(&style["ballot_eml"])?.to_owned()
        } else {
            format!(
                "{}{}{}",
                text(&style["ballot_eml_prefix"])?,
                text(&event["ballot_eml_presentation"])?,
                text(&style["ballot_eml_suffix"])?
            )
        };
        Ok(serde_json::from_str(&eml)?)
    }

    pub fn cast_five(&self) -> Result<()> {
        let mut receipts = HashSet::new();
        for (index, selected) in fixture::BALLOTS.iter().enumerate() {
            let mut stage = Check::SignIn;
            let result = (|| -> Result<()> {
                let user = fixture::voter(&self.tag, index + 1);
                let token = self.login(&user).context("Login")?;
                stage = Check::BallotStyle;
                let status = self.status(&token)?;
                let files = crate::expect_rows(
                    status["get_ballot_files_urls"].get("files"),
                    1,
                    Check::BallotStyle,
                )?;
                let style = self.style(&files[0])?;
                stage = Check::Encrypt;
                let choices = fixture::choices(&style, &self.contest, selected)?;
                let ballot = self.encrypt(&style, &choices)?;
                ensure!(
                    ballot["electionId"] == self.election,
                    "Encryption targeted a different election"
                );
                stage = Check::CastRequest;
                let mutation = query(include_str!(
                    "../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
                ))?;
                let cast = self.query(
                    Some(&token),
                    mutation,
                    json!({"electionId":self.election,
                "ballotId":text(&ballot["ballotId"])?, "content":text(&ballot["content"])?}),
                )?;
                let receipt = &cast["insert_cast_vote"];
                check_receipt(&self.event, &self.election, &ballot, receipt)?;
                stage = Check::ReadStored;
                let after = self.status(&token)?;
                let rows = crate::expect_rows(
                    after.get("sequent_backend_cast_vote"),
                    1,
                    Check::StoredRows,
                )?;
                let vote = &rows[0];
                check_stored(&self.event, &self.election, receipt, vote)?;
                if !receipts.insert(text(&receipt["ballot_id"])?.to_owned()) {
                    return Err(Failure::new(Check::ReceiptDuplicate, Observed::Duplicate).into());
                }
                Ok(())
            })();
            if let Err(error) = result {
                let mut detail = crate::safe_failure(&error, stage);
                detail.ballot = Some((index + 1) as u8);
                return Err(detail.into());
            }
        }
        Ok(())
    }
}

fn same(value: Option<&Value>, expected: &str, check: Check) -> Result<()> {
    match value.and_then(Value::as_str) {
        Some(actual) if actual == expected => Ok(()),
        Some(_) => Err(Failure::new(check, Observed::Mismatch).into()),
        None => Err(Failure::new(check, Observed::kind(value)).into()),
    }
}

pub(super) fn check_receipt(
    event: &str,
    election: &str,
    ballot: &Value,
    receipt: &Value,
) -> Result<()> {
    if !receipt.is_object() {
        return Err(Failure::new(Check::Receipt, Observed::kind(Some(receipt))).into());
    }
    same(receipt.get("election_id"), election, Check::ReceiptElection)?;
    same(receipt.get("election_event_id"), event, Check::ReceiptEvent)?;
    same(
        receipt.get("ballot_id"),
        text(&ballot["ballotId"])?,
        Check::ReceiptBallot,
    )?;
    same(
        receipt.get("content"),
        text(&ballot["content"])?,
        Check::ReceiptContent,
    )?;
    // The action serializes Vec<u8>. The synthetic with-signature fixture must
    // not receive the unsigned sentinel ([0; 64]).
    let value = receipt.get("cast_ballot_signature");
    let signature = value
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::new(Check::ReceiptSignature, Observed::kind(value)))?;
    let invalid = if signature.len() != 64 {
        Some(Observed::count(signature.len() as u64))
    } else if signature
        .iter()
        .any(|byte| !matches!(byte.as_u64(), Some(0..=255)))
    {
        Some(Observed::NonByte)
    } else if signature.iter().all(|byte| byte.as_u64() == Some(0)) {
        Some(Observed::ZeroSignature)
    } else {
        None
    };
    if let Some(actual) = invalid {
        return Err(Failure::new(Check::ReceiptSignature, actual).into());
    }
    Ok(())
}

fn check_stored(event: &str, election: &str, receipt: &Value, vote: &Value) -> Result<()> {
    let id = receipt.get("id");
    let id = id
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Failure::new(Check::StoredId, Observed::kind(id)))?;
    same(vote.get("id"), id, Check::StoredId)?;
    same(vote.get("election_event_id"), event, Check::StoredEvent)?;
    same(vote.get("election_id"), election, Check::StoredElection)?;
    if vote["status"] == "discarded" {
        return Err(Failure::new(Check::StoredStatus, Observed::Discarded).into());
    }
    same(vote.get("status"), "valid", Check::StoredStatus)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_is_bound_to_realm_and_callback() {
        let form = r#"<form id='kc-form-login' action='/realms/xyz/login-actions/authenticate?a=b&amp;c=d'>"#;
        assert_eq!(form_url(form, "xyz").unwrap().query(), Some("a=b&c=d"));
        assert!(form_url(form, "other").is_err());
        assert!(authorization_code("r#state=a&code=b", "r", "wrong").is_err());
        assert!(authorization_code("r#state=a&state=a&code=b", "r", "a").is_err());
        assert_eq!(
            authorization_code("r#state=a&code=b", "r", "a").unwrap(),
            "b"
        );
    }
    #[test]
    fn reject_substitution_or_mismatched_vote() {
        let ballot = json!({"ballotId":"b","content":"encrypted"});
        let receipt = json!({"id":"id","election_id":"e","election_event_id":"ev","ballot_id":"b","content":"encrypted","cast_ballot_signature":vec![1u8;64]});
        let vote = json!({"id":"id","election_event_id":"ev","election_id":"e","status":"valid"});
        check_receipt("ev", "e", &ballot, &receipt).unwrap();
        check_stored("ev", "e", &receipt, &vote).unwrap();
        for key in [
            "content",
            "cast_ballot_signature",
            "ballot_id",
            "election_id",
            "election_event_id",
        ] {
            let mut changed = receipt.clone();
            changed[key] = Value::Null;
            assert!(check_receipt("ev", "e", &ballot, &changed).is_err());
        }
        for signature in [
            json!(vec![0u8; 64]),
            json!(vec![1u8; 63]),
            json!(vec![256u16; 64]),
            json!("s"),
        ] {
            let mut changed = receipt.clone();
            changed["cast_ballot_signature"] = signature;
            assert!(check_receipt("ev", "e", &ballot, &changed).is_err());
        }
        let mut changed = vote.clone();
        changed["status"] = json!("discarded");
        assert!(check_stored("ev", "e", &receipt, &changed).is_err());
    }
    #[test]
    fn reports_signature_type_without_copying_ballot_or_service_values() {
        let ballot = json!({"ballotId":"secret-id","content":"secret-ciphertext"});
        let receipt = json!({"id":"private-reference","election_id":"private-election",
            "election_event_id":"private-event","ballot_id":"secret-id","content":"secret-ciphertext",
            "cast_ballot_signature":"private-token-not-bytes"});
        let error =
            check_receipt("private-event", "private-election", &ballot, &receipt).unwrap_err();
        let mut failure = crate::safe_failure(&error, Check::CastRequest);
        failure.ballot = Some(2);
        assert_eq!(failure.detail(), "Ballot 2 of 5: receipt signature");
        assert_eq!(failure.expected(), "64 bytes and not all zero");
        assert_eq!(failure.actual_label(), "JSON string");
        assert!(!failure.to_string().contains("private"));
        assert!(!serde_json::to_string(&failure).unwrap().contains("secret"));
    }
}
