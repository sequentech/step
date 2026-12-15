// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use std::io::Write;

const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const REALM: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const REALM_ID: &str = "9c67adb8-ae12-43ad-a3f4-2bc275fc888a";
const FIXTURE_CONFIGS: [&str; 2] = [
    "0495d7fa-718e-42ed-9208-d1fba496c8f1",
    "31b33e7f-781d-4b4f-b8cf-23987c87ea56",
];
const BROWSER: &str = "/opt/step-e2e/browser/admin-replay.mjs";
const ENDPOINT: &str = "ws://voting-portal:3333/";

fn fixture_mode(realm: &Value, executions: &Value) -> Result<&'static str> {
    ensure!(
        realm["id"] == REALM_ID
            && realm["realm"] == REALM
            && realm["browserFlow"] == "sequent browser flow"
    );
    let mut in_email = false;
    let mut config = None;
    for item in array(executions)? {
        if item["authenticationFlow"] == true {
            in_email = item["displayName"] == "Email Message OTP Subflow";
        } else if in_email && item["providerId"] == "message-otp-authenticator" {
            ensure!(config.is_none());
            config = FIXTURE_CONFIGS
                .into_iter()
                .find(|id| item["authenticationConfig"] == *id);
            ensure!(config.is_some());
        }
    }
    config.context("Unknown disposable email OTP configuration")
}

struct RestoreOtp<'a> {
    client: &'a Client,
    endpoint: String,
    token: String,
    original: Value,
    pending: bool,
}

impl RestoreOtp<'_> {
    fn put(&self, value: &Value) -> Result<()> {
        let response = self
            .client
            .put(&self.endpoint)
            .bearer_auth(&self.token)
            .json(value)
            .send()?;
        ensure!(response.status() == reqwest::StatusCode::NO_CONTENT);
        Ok(())
    }

    fn restore(&mut self) -> Result<()> {
        self.put(&self.original)?;
        let observed: Value = self
            .client
            .get(&self.endpoint)
            .bearer_auth(&self.token)
            .send()?
            .error_for_status()?
            .json()?;
        ensure!(
            observed["id"] == self.original["id"]
                && observed["config"]["test-mode"] == self.original["config"]["test-mode"]
        );
        self.pending = false;
        Ok(())
    }
}

impl Drop for RestoreOtp<'_> {
    fn drop(&mut self) {
        if self.pending && self.restore().is_err() {
            eprintln!("Synthetic Admin replay could not restore test OTP mode; remove its disposable stack");
        }
    }
}

fn browser(payload: Value) -> Result<()> {
    let mut child = Command::new("/usr/local/bin/node")
        .arg(BROWSER)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .context("Missing private browser pipe")
        .and_then(|mut stdin| {
            stdin
                .write_all(&serde_json::to_vec(&payload)?)
                .map_err(Into::into)
        });
    if written.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    written?;
    ensure!(status.success(), "Admin Portal browser check failed");
    Ok(())
}

pub fn inspect(driver: &Driver) -> Result<()> {
    inspect_with(driver, None)
}
pub(super) fn inspect_with(driver: &Driver, form: Option<Value>) -> Result<()> {
    ensure!(form.is_none() || env::var("STEP_E2E_NATIVE_ADMIN_FORMS").as_deref() == Ok("true"));
    ensure!(
        env::var("STEP_E2E_NATIVE_ADMIN_REPLAY").as_deref() == Ok("true")
            && env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok(ENDPOINT)
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
            && driver.tenant == TENANT
            && env::var("ADMIN_USERNAME").as_deref() == Ok("admin")
    );
    Uuid::parse_str(&driver.event)?;
    // Unlike the app UI, this is the existing fixture's local test-only OTP setup.
    // Only the literal Docker hostname and original imported realm IDs are accepted.
    let auth: Value = driver
        .http
        .post(format!(
            "{KEYCLOAK}/realms/master/protocol/openid-connect/token"
        ))
        .form(&[
            ("grant_type", "password"),
            ("client_id", "admin-cli"),
            ("username", &env::var("KEYCLOAK_ADMIN")?),
            ("password", &env::var("KEYCLOAK_ADMIN_PASSWORD")?),
            ("scope", "openid"),
        ])
        .send()?
        .error_for_status()?
        .json()?;
    let token = text(&auth["access_token"])?;
    let realm_root = format!("{KEYCLOAK}/admin/realms/{REALM}");
    let read = |url: &str| -> Result<Value> {
        Ok(driver
            .http
            .get(url)
            .bearer_auth(token)
            .send()?
            .error_for_status()?
            .json()?)
    };
    let realm = read(&realm_root)?;
    let flows = read(&format!(
        "{realm_root}/authentication/flows/sequent%20browser%20flow/executions"
    ))?;
    let id = fixture_mode(&realm, &flows)?;
    let endpoint = format!("{realm_root}/authentication/config/{id}");
    let original = read(&endpoint)?;
    ensure!(original["id"] == id && original["alias"] == "email-sms");
    let code = text(&original["config"]["test-mode-code"])?;
    ensure!(code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()));
    ensure!(original["config"]["test-mode"].as_str() == Some("false"));

    let payload = json!({
        "form":form,"tenant": TENANT, "event": driver.event, "eventName":format!("Council election {}", driver.tag),
        "user":"admin", "password":env::var("ADMIN_PASSWORD")?, "code":code,
    });
    let mut test_config = original.clone();
    test_config["config"]["test-mode"] = "true".into();
    let mut guard = RestoreOtp {
        client: &driver.http,
        endpoint,
        token: token.to_owned(),
        original,
        // Restore even if the write times out after Keycloak has changed it.
        pending: true,
    };
    let result = guard.put(&test_config).and_then(|_| browser(payload));
    guard.restore()?;
    result?;
    if form.is_none() {
        println!("Admin replay: verified the exact synthetic event in the real Admin Portal");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_other_realm_and_otp_flow_identities() {
        let realm = json!({"id":REALM_ID,"realm":REALM,"browserFlow":"sequent browser flow"});
        let fixture = json!([
            {"authenticationFlow":true,"displayName":"Email Message OTP Subflow"},
            {"providerId":"message-otp-authenticator","authenticationConfig":FIXTURE_CONFIGS[0]}
        ]);
        assert_eq!(fixture_mode(&realm, &fixture).unwrap(), FIXTURE_CONFIGS[0]);
        let mut off = realm.clone();
        off["id"] = "different".into();
        assert!(fixture_mode(&off, &fixture).is_err());
        let mut off = fixture.clone();
        off[1]["authenticationConfig"] = "unknown-config".into();
        assert!(fixture_mode(&realm, &off).is_err());
        off = fixture.clone();
        off[0]["displayName"] = "other".into();
        assert!(fixture_mode(&realm, &off).is_err());
        let mut duplicate = fixture.as_array().unwrap().clone();
        duplicate.push(fixture[1].clone());
        assert!(fixture_mode(&realm, &json!(duplicate)).is_err());
    }
}
