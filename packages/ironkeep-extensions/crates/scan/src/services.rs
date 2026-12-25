// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The services that we ask ourselves: whether two pictures show the same person, and whether a photo shows a real document.

use crate::{
    report::Trouble,
    sessions::Picture,
    settings::{Faces, Genuine, base},
};
use ironkeep::ik_core::App;
use serde_json::{Value, json};
use std::{error::Error, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The answers are small.
const LARGEST: usize = 1024 * 1024;
/// How long to wait before asking again, when a service is restarted or busy.
const PAUSES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

/// Whether two pictures show the same person, and how much they are alike, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Likeness {
    Same(f64),
    Other(f64),
    /// One of the pictures has no face, or more than there may be.
    NoFace,
}

impl Faces {
    /// `one` has one face. In `other`, the portrait of a document can be next to the face, if `many` says so.
    pub async fn compare(&self, app: &App, one: &Picture, other: &Picture, many: bool) -> Result<Likeness, Trouble> {
        let body = json!({
            "image_1_base64": one.as_base64(), "image_2_base64": other.as_base64(), "allow_multiple_faces": many,
        });
        let answer = post(app, &format!("{}/facematch11/compare_images", base(&self.url)), &body).await?;
        likeness(&answer, self.least).ok_or(Trouble::Malformed)
    }
}

/// The service has a limit of its own, and the stricter one counts.
fn likeness(answer: &Value, least: f64) -> Option<Likeness> {
    let number = |name: &str| answer.get(name)?.as_f64();
    let code = |name: &str| answer.get(name)?.get("code")?.as_i64();
    let (is_same, similarity, threshold) =
        (answer.get("success")?.as_bool()?, number("similarity")?, number("threshold")?);
    if (code("image_1_status")?, code("image_2_status")?) != (0, 0) {
        return Some(Likeness::NoFace);
    }
    let is_same = is_same && similarity >= least.max(threshold);
    Some(if is_same { Likeness::Same(similarity) } else { Likeness::Other(similarity) })
}

/// Whether a photo shows a real document, and not a copy or a screen. With the lowest probability of all checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Judgement {
    Real(f64),
    Fake(f64),
    /// The photo is not good enough to tell.
    Unclear,
}

impl Genuine {
    pub async fn judge(&self, app: &App, photo: &Picture) -> Result<Judgement, Trouble> {
        let checks: Vec<_> =
            self.checks.iter().map(|name| json!({"pipeline_name": name, "calibration": self.calibration})).collect();
        let body = json!({"image": photo.as_base64(), "pipelines": checks, "errors_to_ignore": []});
        let answer = post(app, &format!("{}/check_liveness", base(&self.url)), &body).await?;
        judgement(&answer, &self.checks, self.least).ok_or(Trouble::Malformed)
    }
}

/// Every check has to be in the answer: one that is missing has not passed.
fn judgement(answer: &Value, checks: &[String], least: f64) -> Option<Judgement> {
    let results = answer.get("pipeline_results")?.as_array()?;
    let mut lowest = f64::INFINITY;
    let mut is_clear = true;
    for name in checks {
        let is_it = |result: &&Value| result.get("pipeline_name").and_then(Value::as_str) == Some(name);
        let result = results.iter().find(is_it)?.get("result")?;
        let code = result.get("status_code")?.as_str()?;
        if code == "OK" {
            lowest = lowest.min(result.get("liveness_probability")?.as_f64()?);
        } else {
            is_clear = false;
            // Such as that it is blurred or too small.
            let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect();
            tracing::info!(check = name, code, "the photo of a document cannot be judged");
        }
    }
    let judge = if lowest >= least { Judgement::Real } else { Judgement::Fake };
    Some(if is_clear { judge(lowest) } else { Judgement::Unclear })
}

/// Sends a request, again if the service seems to be away for a moment. The answer is an object.
async fn post(app: &App, url: &str, body: &Value) -> Result<Value, Trouble> {
    let mut pauses = PAUSES.into_iter();
    loop {
        let trouble = match once(app, url, body).await {
            Ok(answer) => return Ok(answer),
            Err(trouble) => trouble,
        };
        let may_pass = !matches!(trouble, Trouble::Malformed | Trouble::Http(..500));
        match pauses.next().filter(|_| may_pass) {
            Some(pause) => tokio::time::sleep(pause).await,
            None => {
                tracing::warn!(trouble = trouble.as_str(), "a service for documents gives no answer");
                return Err(trouble);
            }
        }
    }
}

async fn once(app: &App, url: &str, body: &Value) -> Result<Value, Trouble> {
    let (status, body) = send(app, url, body, TIMEOUT).await?;
    if status != 200 {
        return Err(Trouble::Http(status));
    }
    serde_json::from_slice(&body).ok().filter(Value::is_object).ok_or(Trouble::Malformed)
}

/// Posts JSON, and gives the status and the body of the answer.
pub async fn send(app: &App, url: &str, body: &Value, timeout: Duration) -> Result<(u16, Vec<u8>), Trouble> {
    let mut response = app.http.post(url).json(body).timeout(timeout).send().await.map_err(|error| trouble(&error))?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| trouble(&error))? {
        if bytes.len() + chunk.len() > LARGEST {
            return Err(Trouble::Malformed);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((response.status().as_u16(), bytes))
}

/// Only the text of a cause says that no secure connection came about.
fn is_tls(error: &reqwest::Error) -> bool {
    let mut cause = error.source();
    while let Some(error) = cause {
        let text = error.to_string().to_lowercase();
        if ["certificate", "tls", "handshake"].iter().any(|word| text.contains(word)) {
            return true;
        }
        cause = error.source();
    }
    false
}

fn trouble(error: &reqwest::Error) -> Trouble {
    if error.is_timeout() {
        Trouble::Timeout
    } else if is_tls(error) {
        Trouble::Tls
    } else if error.is_connect() {
        Trouble::Connection
    } else {
        Trouble::Transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_are_the_same_above_both_limits() {
        let answer = |change: &dyn Fn(&mut Value)| {
            let mut answer = json!({
                "success": true, "similarity": 0.8, "threshold": 0.6,
                "image_1_status": {"code": 0}, "image_2_status": {"code": 0},
            });
            change(&mut answer);
            answer
        };
        for (answer, expected) in [
            (answer(&|_| ()), Some(Likeness::Same(0.8))),
            (answer(&|it| it["success"] = json!(false)), Some(Likeness::Other(0.8))),
            (answer(&|it| it["similarity"] = json!(0.67)), Some(Likeness::Same(0.67))),
            (answer(&|it| it["similarity"] = json!(0.66)), Some(Likeness::Other(0.66))),
            (answer(&|it| it["threshold"] = json!(0.81)), Some(Likeness::Other(0.8))),
            (answer(&|it| it["image_1_status"]["code"] = json!(2)), Some(Likeness::NoFace)),
            (answer(&|it| it["image_2_status"]["code"] = json!(1)), Some(Likeness::NoFace)),
            (answer(&|it| it["image_2_status"] = json!(null)), None),
            (answer(&|it| it["similarity"] = json!("0.8")), None),
            (answer(&|it| it["success"] = json!(null)), None),
        ] {
            assert_eq!(likeness(&answer, 0.67), expected, "{answer}");
        }
    }

    #[test]
    fn a_document_is_real_if_every_check_says_so() {
        let checks = ["one".to_owned(), "two".to_owned()];
        let result = |name: &str, code: &str, probability: Value| json!({"pipeline_name": name, "result": {"status_code": code, "liveness_probability": probability}});
        let one = result("one", "OK", json!(0.9));
        for (two, expected) in [
            (result("two", "OK", json!(0.4)), Some(Judgement::Real(0.4))),
            (result("two", "OK", json!(0.39)), Some(Judgement::Fake(0.39))),
            (result("two", "TOO_BLURRY", json!(null)), Some(Judgement::Unclear)),
            (result("two", "OK", json!(null)), None),
            (result("three", "OK", json!(1)), None),
            (json!({"pipeline_name": "two"}), None),
        ] {
            let answer = json!({"pipeline_results": [one, two]});
            assert_eq!(judgement(&answer, &checks, 0.4), expected, "{answer}");
        }
        assert_eq!(judgement(&json!({}), &checks, 0.4), None);
    }
}
