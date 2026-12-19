// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot bootstrap`: waits for a fresh stack's super tenant, then
//! prepares its administrator and trustees, from inside the Compose network
//! (the driver service). Ported from `scripts/e2e/journeys/bootstrap.py`.
//!
//! Exit status 0 means ready; 3 means the tenant realm's keys are published
//! but Hasura still rejects tenant tokens, and the run script restarts
//! graphql-engine once and bootstraps again; any other failure exits 1.
//!
//! Both product lines give the generated `api-key-client` the stack's
//! synthetic secret, give the administrator its password and, when Keycloak
//! says the account is not set up, its email-code enrolment (through the
//! authenticator's own test mode, switched back afterwards), and point a
//! step-cli session at the stack. They differ in the trustees:
//! - OVCS registers the two native trustee daemons by the keys
//!   `trustee public-keys` reads from `packages/trustee/dev/<name>.toml`,
//!   enrols their accounts as the administrator's, and gives the sealed
//!   runners' clients their secrets when the stack sets them;
//! - release 10.1 registers the two Braid trustees by the signing keys in
//!   `packages/braid/scripts/<name>.toml`.
//!
//! `bootstrap.json` in `STEP_E2E_OUTPUT_DIR` records each step's time and
//! whether the administrator was enrolled.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use serde_json::{json, Value as Json};

use crate::libraries::journeys::client::{
    self, env, env_or_empty, http_get, tenant_id, tenant_realm, wait_until, Error, Hasura,
    Keycloak, PasswordGrantError, StepCli,
};
use crate::libraries::journeys::{diagnostics, voting};
use crate::libraries::process::Unbounded;
use crate::libraries::settings::is_falsy;
use crate::libraries::{product, py, scratch};
use crate::library::Failure;

/// The exit status that asks the run script to restart graphql-engine.
pub const HASURA_RESTART_NEEDED: u8 = 3;

/// The stack's two trustees.
pub const TRUSTEES: [&str; 2] = ["trustee1", "trustee2"];

/// How long each wait may take, in seconds, and how often it polls.
pub struct Timeouts {
    /// The super tenant's row in Hasura.
    pub tenant: u64,
    /// The tenant realm's signing keys in Keycloak.
    pub keys: u64,
    /// Those keys in the published JWKS.
    pub published: u64,
    /// Hasura accepting an administrator token.
    pub hasura: u64,
    /// The pause between polls of the tenant row.
    pub tenant_interval: f64,
    /// The pause between the other polls.
    pub interval: f64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            tenant: 600,
            keys: 300,
            published: 300,
            hasura: 90,
            tenant_interval: 3.0,
            interval: 2.0,
        }
    }
}

/// `Some(value)` when `value` is not empty, as Python's truthiness reads a set.
fn some_if_any(value: BTreeSet<String>) -> Option<BTreeSet<String>> {
    (!value.is_empty()).then_some(value)
}

/// The key IDs Keycloak signs the tenant realm's tokens with; none until the realm answers.
///
/// # Errors
/// A transport failure (retried by the wait) or an answer without `keys`.
pub fn realm_signing_kids() -> Result<BTreeSet<String>, Error> {
    let response = http_get(&format!(
        "{}/realms/{}/protocol/openid-connect/certs",
        client::keycloak_url()?,
        tenant_realm()?
    ))?;
    if response.status != 200 {
        return Ok(BTreeSet::new());
    }
    let body = response.json()?;
    Ok(py::at(&body, "keys")?
        .as_array()
        .into_iter()
        .flatten()
        .filter(|key| key.get("use") == Some(&json!("sig")))
        .filter_map(|key| key.get("kid").map(py::str))
        .collect())
}

/// The key IDs of the published JWKS; none while it is missing or not JSON.
///
/// # Errors
/// A transport failure (retried by the wait) or JSON without `keys`.
pub fn published_kids() -> Result<BTreeSet<String>, Error> {
    let response = http_get(&format!(
        "{}/{}/{}",
        client::s3_url()?,
        env("AWS_S3_PUBLIC_BUCKET")?,
        env("AWS_S3_JWKS_CERTS_PATH")?
    ))?;
    if response.status != 200 {
        return Ok(BTreeSet::new());
    }
    let Ok(body) = serde_json::from_slice::<Json>(&response.body) else {
        return Ok(BTreeSet::new());
    };
    Ok(py::at(&body, "keys")?
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|key| key.get("kid").map(py::str))
        .collect())
}

/// The super tenant's row, once Hasura has it.
fn tenant_row() -> Result<Option<Json>, Error> {
    let data = Hasura::admin()?.query(
        "query($id: uuid!) { sequent_backend_tenant(where: {id: {_eq: $id}}) { id slug } }",
        json!({"id": tenant_id()?}),
    )?;
    Ok(py::at(&data, "sequent_backend_tenant")?
        .as_array()
        .and_then(|rows| rows.first().cloned()))
}

/// The only client `client_id` of the tenant realm, enabled with `secret`.
fn set_client_secret(
    keycloak: &mut Keycloak,
    client_id: &str,
    secret: &str,
) -> Result<(), Failure> {
    let realm = tenant_realm()?;
    let clients = keycloak.admin(
        "GET",
        &format!("{realm}/clients?clientId={client_id}"),
        None,
        &[200],
    )?;
    let clients = clients.as_array().cloned().unwrap_or_default();
    if clients.len() != 1 {
        return Err(py::assertion(format!(
            "Expected one {client_id} in {realm}"
        )));
    }
    let id = py::str(py::at(&clients[0], "id")?);
    keycloak.admin(
        "PUT",
        &format!("{realm}/clients/{id}"),
        Some(&json!({"enabled": true, "secret": secret})),
        &[204],
    )?;
    Ok(())
}

/// Gives this isolated stack's generated client the synthetic fixture secret: tenant
/// creation rotates client secrets, so the template's is not the new realm's. step-cli and
/// the administrator's token use it.
fn configure_api_client(keycloak: &mut Keycloak) -> Result<(), Failure> {
    set_client_secret(keycloak, "api-key-client", &env("API_KEY_CLIENT_SECRET")?)
}

/// OVCS: gives the sealed runners' clients this stack's synthetic secrets, when the stack
/// sets them (only the sealed overlay does).
fn configure_runner_clients(keycloak: &mut Keycloak) -> Result<(), Failure> {
    for name in TRUSTEES {
        let secret = env_or_empty(&format!("{}_RUNNER_CLIENT_SECRET", name.to_uppercase()));
        if !secret.is_empty() {
            set_client_secret(keycloak, &format!("{name}-runner"), &secret)?;
        }
    }
    Ok(())
}

/// The tenant realm's user `username` and its admin path.
fn user(keycloak: &mut Keycloak, username: &str) -> Result<(Json, String), Failure> {
    let realm = tenant_realm()?;
    let user = keycloak.user(&realm, username)?;
    let path = format!("{realm}/users/{}", py::str(py::at(&user, "id")?));
    Ok((user, path))
}

fn credentials(keycloak: &mut Keycloak, path: &str) -> Result<Json, Failure> {
    Ok(keycloak.admin("GET", &format!("{path}/credentials"), None, &[200])?)
}

fn has_credential(credentials: &Json, kind: &str) -> bool {
    credentials
        .as_array()
        .into_iter()
        .flatten()
        .any(|credential| credential.get("type") == Some(&json!(kind)))
}

/// Gives a seeded platform account its initial password, as an operator would. The realm
/// template carries no passwords and asks the owner to choose one; a password already set stays.
fn set_password(keycloak: &mut Keycloak, username: &str, password: &str) -> Result<(), Failure> {
    let (_, path) = user(keycloak, username)?;
    if has_credential(&credentials(keycloak, &path)?, "password") {
        return Ok(());
    }
    keycloak.admin(
        "PUT",
        &format!("{path}/reset-password"),
        Some(&json!({"type": "password", "value": password, "temporary": false})),
        &[204],
    )?;
    Ok(())
}

/// The profile fields a first login requires, completed where the account lacks them.
fn completed_profile(user: &Json, username: &str) -> Option<Json> {
    let missing = ["email", "firstName", "lastName"]
        .iter()
        .any(|field| user.get(*field).is_none_or(is_falsy));
    if !missing {
        return None;
    }
    let mut profile = user.as_object().cloned().unwrap_or_default();
    profile.remove("userProfileMetadata");
    let or = |field: &str, fallback: String| {
        user.get(field)
            .filter(|value| !is_falsy(value))
            .cloned()
            .unwrap_or(Json::String(fallback))
    };
    profile.insert(
        "email".into(),
        or("email", format!("{username}@example.invalid")),
    );
    profile.insert("emailVerified".into(), json!(true));
    profile.insert("firstName".into(), or("firstName", username.to_string()));
    profile.insert("lastName".into(), or("lastName", "E2E".to_string()));
    Some(Json::Object(profile))
}

fn put_config(keycloak: &mut Keycloak, config: &Json) -> Result<(), Failure> {
    let id = py::str(py::at(config, "id")?);
    keycloak.admin(
        "PUT",
        &format!("{}/authentication/config/{id}", tenant_realm()?),
        Some(config),
        &[204],
    )?;
    Ok(())
}

/// Completes a seeded platform account's first login, as an operator would: tenants
/// require two-factor enrolment, and a password grant fails with "Account is not fully set
/// up" until it is done. One browser login passes the email code step through the
/// authenticator's own test mode, which records the message-otp credential; the mode is
/// switched back afterwards. False when the account was already enrolled.
fn enroll_mfa(keycloak: &mut Keycloak, username: &str, password: &str) -> Result<bool, Failure> {
    let (account, path) = user(keycloak, username)?;
    if has_credential(&credentials(keycloak, &path)?, "message-otp") {
        return Ok(false);
    }
    if let Some(profile) = completed_profile(&account, username) {
        keycloak.admin("PUT", &path, Some(&profile), &[204])?;
    }
    let mut config = voting::email_otp_config(keycloak)?;
    let settings = config
        .get_mut("config")
        .and_then(Json::as_object_mut)
        .ok_or_else(|| py::key_error("config"))?;
    let original = settings.get("test-mode").cloned().unwrap_or(json!("false"));
    let code = settings
        .get("test-mode-code")
        .map_or_else(|| "123456".to_string(), py::str);
    settings.insert("test-mode".into(), json!("true"));
    put_config(keycloak, &config)?;
    let login = Keycloak::browser_login(
        &tenant_realm()?,
        "admin-portal",
        "http://127.0.0.1:3002/",
        username,
        password,
        Some(&code),
    );
    if let Some(settings) = config.get_mut("config").and_then(Json::as_object_mut) {
        settings.insert("test-mode".into(), original);
    }
    let restored = put_config(keycloak, &config);
    login?;
    restored?;
    let credentials = credentials(keycloak, &path)?;
    if !has_credential(&credentials, "message-otp") {
        return Err(py::assertion(format!(
            "Login for {username} did not enroll a message-otp credential: {}",
            py::repr(&credentials)
        )));
    }
    Ok(true)
}

/// A failure before the grant was asked for, as the grant's own error.
fn not_asked(failure: Failure) -> Result<PasswordGrantError, Error> {
    Err(Error::Fail(failure))
}

/// The administrator's password grant through the API key client, the one step-cli uses.
#[allow(
    clippy::result_large_err,
    reason = "a refused grant carries Keycloak's answer, as Keycloak::password_grant does"
)]
fn admin_grant() -> Result<Json, Result<PasswordGrantError, Error>> {
    let realm = tenant_realm().map_err(not_asked)?;
    let user = env("ADMIN_USERNAME").map_err(not_asked)?;
    let password = env("ADMIN_PASSWORD").map_err(not_asked)?;
    let secret = env("API_KEY_CLIENT_SECRET").map_err(not_asked)?;
    Keycloak::password_grant(&realm, "api-key-client", &user, &password, Some(&secret))
}

/// Enrols the administrator only when Keycloak refuses its grant because the account is
/// not set up yet: true when `enroll` ran. Any other refusal fails.
///
/// # Errors
/// Another refusal, a transport failure, or the enrolment's own.
#[allow(
    clippy::result_large_err,
    reason = "the grant's refusal is the one Keycloak::password_grant returns"
)]
pub fn enroll_admin_if_not_set_up(
    grant: Result<Json, Result<PasswordGrantError, Error>>,
    enroll: impl FnOnce() -> Result<bool, Failure>,
) -> Result<bool, Failure> {
    match grant {
        Ok(_) => Ok(false),
        Err(Ok(refused))
            if refused.code == json!("invalid_grant")
                && refused.description == json!("Account is not fully set up") =>
        {
            enroll()
        }
        Err(Ok(refused)) => Err(refused.into()),
        Err(Err(error)) => Err(error.into()),
    }
}

/// Whether Hasura accepts an administrator token and shows it this tenant alone; `None`
/// while it reports errors.
fn hasura_accepts_admin_token() -> Result<Option<()>, Error> {
    let token = voting::admin_token()?;
    let result = Hasura::with_token(&token, None)
        .execute("{ sequent_backend_tenant { id } }", Json::Null)?;
    if result.get("errors").is_some_and(|errors| !is_falsy(errors)) {
        return Ok(None);
    }
    let ids: Vec<String> = py::at(py::at(&result, "data")?, "sequent_backend_tenant")?
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("id").map(py::str))
        .collect();
    Ok((ids == [tenant_id()?]).then_some(()))
}

/// OVCS: a trustee's public keys, as `trustee public-keys` reads them from its dev config.
fn trustee_public_keys(root: &Path, name: &str) -> Result<Json, Failure> {
    let binary = crate::libraries::process::in_bin_dir("trustee")
        .unwrap_or_else(|| Path::new("/opt/step-e2e/bin/trustee").to_path_buf());
    let config = root.join(format!("packages/trustee/dev/{name}.toml"));
    let output = std::process::Command::new(&binary)
        .args(["public-keys", "--trustee-config"])
        .arg(&config)
        .output()
        .map_err(|error| client::named("OSError", format!("{}: {error}", binary.display())))?;
    if !output.status.success() {
        return Err(client::named(
            "CalledProcessError",
            format!(
                "{} public-keys for {name} exited {}:\n{}",
                binary.display(),
                output.status,
                diagnostics::summary(&String::from_utf8_lossy(&output.stderr))
            ),
        ));
    }
    py::json_loads_bytes(&output.stdout)
}

/// OVCS: registers the Compose trustees by the signing keys their services use, and refuses
/// one registered under another key. The keys are compared before step-cli's output is
/// redacted, so equal login names and test passwords cannot hide a swapped key.
fn seed_native_trustees(root: &Path, cli: &StepCli) -> Result<(), Failure> {
    let mut keys = BTreeMap::new();
    for name in TRUSTEES {
        keys.insert(name, trustee_public_keys(root, name)?);
    }
    let expected: Vec<(String, String)> = TRUSTEES
        .iter()
        .map(|name| {
            Ok((
                (*name).to_string(),
                py::str(py::at(&keys[*name], "signing_public_key")?),
            ))
        })
        .collect::<Result<_, Failure>>()?;
    let matches = cli.trustee_matches(&mut Unbounded, &expected)?;
    for name in TRUSTEES {
        match matches.iter().find(|(known, _)| known == name) {
            None => {
                let signing = py::str(py::at(&keys[name], "signing_public_key")?);
                let sharing = py::str(py::at(&keys[name], "share_encryption_public_key")?);
                cli.step(
                    &mut Unbounded,
                    &[
                        "create-trustee",
                        "--name",
                        name,
                        "--public-key",
                        &signing,
                        "--share-encryption-public-key",
                        &sharing,
                    ],
                )?;
            }
            Some((_, false)) => {
                return Err(client::named(
                    "RuntimeError",
                    "A registered trustee has a different signing key",
                ))
            }
            Some((_, true)) => {}
        }
    }
    Ok(())
}

/// OVCS: completes the first login the unattended trustee daemons need.
fn enroll_trustees(keycloak: &mut Keycloak) -> Result<(), Failure> {
    let realm = tenant_realm()?;
    let client_id = env("TRUSTEE_KEYCLOAK_CLIENT_ID")?;
    let secret = env_or_empty("TRUSTEE_KEYCLOAK_CLIENT_SECRET");
    for name in TRUSTEES {
        let password = env(&format!("{}_PASSWORD", name.to_uppercase()))?;
        set_password(keycloak, name, &password)?;
        enroll_mfa(keycloak, name, &password)?;
        Keycloak::password_grant(&realm, &client_id, name, &password, Some(&secret)).map_err(
            |error| match error {
                Ok(refused) => Failure::from(refused),
                Err(error) => error.into(),
            },
        )?;
    }
    Ok(())
}

/// Release 10.1: the `signing_key_pk` of a Braid trustee's TOML configuration.
pub fn braid_signing_key(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "signing_key_pk" {
            return None;
        }
        let value = value.trim();
        let inner = value.strip_prefix('"')?.strip_suffix('"')?;
        (!inner.contains('"') && !inner.contains('\\')).then(|| inner.to_string())
    })
}

/// Release 10.1: registers the public signing keys the two Braid processes use, and refuses
/// a tenant with another trustee or one registered under another key.
fn seed_braid_trustees(root: &Path, cli: &StepCli) -> Result<(), Failure> {
    let data = Hasura::admin()?.query(
        "query ($tenant: uuid!) {\n  sequent_backend_trustee(where: {tenant_id: {_eq: $tenant}}) { name public_key }\n}",
        json!({"tenant": tenant_id()?}),
    )?;
    let registered: BTreeMap<String, String> = py::at(&data, "sequent_backend_trustee")?
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            Ok((
                py::str(py::at(row, "name")?),
                py::str(py::at(row, "public_key")?),
            ))
        })
        .collect::<Result<_, Failure>>()?;
    let unexpected: Vec<&String> = registered
        .keys()
        .filter(|name| !TRUSTEES.contains(&name.as_str()))
        .collect();
    if !unexpected.is_empty() {
        return Err(py::assertion(format!(
            "Unexpected trustees in the isolated tenant: {}",
            py::repr(&json!(unexpected))
        )));
    }
    for name in TRUSTEES {
        let path = root.join(format!("packages/braid/scripts/{name}.toml"));
        let text = std::fs::read_to_string(&path)
            .map_err(|error| client::named("OSError", format!("{}: {error}", path.display())))?;
        let key = braid_signing_key(&text).ok_or_else(|| py::key_error("signing_key_pk"))?;
        match registered.get(name) {
            Some(known) if *known != key => {
                return Err(py::assertion(format!(
                    "{name} is registered with a different Braid key"
                )))
            }
            Some(_) => {}
            None => {
                cli.step(
                    &mut Unbounded,
                    &["create-trustee", "--name", name, "--public-key", &key],
                )?;
            }
        }
    }
    Ok(())
}

/// Each step's time since the start, printed as it is reached.
struct Marks {
    started: Instant,
    seconds: serde_json::Map<String, Json>,
}

impl Marks {
    fn mark(&mut self, step: &str) {
        let elapsed = (self.started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        self.seconds.insert(step.to_string(), json!(elapsed));
        println!("bootstrap: {step} after {elapsed:.1}s");
    }
}

/// Polls `probe` until it holds, with no deadline but `timeout`.
fn wait<T>(
    description: &str,
    probe: impl FnMut() -> Result<Option<T>, Error>,
    timeout: u64,
    interval: f64,
) -> Result<T, Failure> {
    let mut probe = probe;
    wait_until(&mut Unbounded, description, |_| probe(), timeout, interval)
}

/// Bootstraps the stack of the product at `root`; the exit status (0, or 3 for a Hasura
/// restart).
///
/// # Errors
/// Any step that fails.
pub fn bootstrap(root: &Path, timeouts: &Timeouts) -> Result<u8, Failure> {
    let ovcs = product::product_of(root)? == product::OVCS;
    let output = client::output_dir();
    std::fs::create_dir_all(&output)
        .map_err(|error| client::named("OSError", format!("{}: {error}", output.display())))?;
    let mut marks = Marks {
        started: Instant::now(),
        seconds: serde_json::Map::new(),
    };
    let mut keycloak = Keycloak::new();
    wait(
        "the super tenant row",
        tenant_row,
        timeouts.tenant,
        timeouts.tenant_interval,
    )?;
    marks.mark("tenant row");
    let kids = wait(
        "the tenant realm signing keys",
        || realm_signing_kids().map(some_if_any),
        timeouts.keys,
        timeouts.interval,
    )?;
    wait(
        "the tenant realm keys in the published JWKS",
        || Ok(kids.is_subset(&published_kids()?).then_some(())),
        timeouts.published,
        timeouts.interval,
    )?;
    marks.mark("JWKS published");
    configure_api_client(&mut keycloak)?;
    if ovcs {
        configure_runner_clients(&mut keycloak)?;
    }
    set_password(
        &mut keycloak,
        &env("ADMIN_USERNAME")?,
        &env("ADMIN_PASSWORD")?,
    )?;
    let enrolled = enroll_admin_if_not_set_up(admin_grant(), || {
        enroll_mfa(
            &mut keycloak,
            &env("ADMIN_USERNAME")?,
            &env("ADMIN_PASSWORD")?,
        )
    })?;
    marks.mark(if enrolled {
        "administrator enrolled"
    } else {
        "administrator already able to sign in"
    });
    if let Err(failure) = wait(
        "Hasura to accept an administrator token",
        hasura_accepts_admin_token,
        timeouts.hasura,
        timeouts.interval,
    ) {
        if failure.message.starts_with("TimeoutError: ") {
            println!("bootstrap: {}", failure.message);
            return Ok(HASURA_RESTART_NEEDED);
        }
        return Err(failure);
    }
    marks.mark("Hasura accepts administrator tokens");
    let cli = StepCli::new()?;
    let registered = voting::configure_step_cli(&mut Unbounded, &cli).and_then(|()| {
        if ovcs {
            seed_native_trustees(root, &cli)
        } else {
            seed_braid_trustees(root, &cli)
        }
    });
    cli.close();
    registered?;
    if ovcs {
        enroll_trustees(&mut keycloak)?;
        marks.mark("trustees registered and enrolled");
    } else {
        marks.mark("Braid trustees registered");
    }
    let record = json!({"seconds": Json::Object(marks.seconds), "admin_enrolled": enrolled});
    let path = output.join("bootstrap.json");
    let text = serde_json::to_string_pretty(&record).unwrap_or_default();
    std::fs::write(&path, text)
        .map_err(|error| client::named("OSError", format!("{}: {error}", path.display())))?;
    Ok(0)
}

/// `step-robot bootstrap`.
///
/// # Errors
/// A failed step, printed by the dispatcher.
pub fn run(args: &[String]) -> Result<u8> {
    if !args.is_empty() {
        eprintln!("usage: step-robot bootstrap");
        return Ok(2);
    }
    let outcome = bootstrap(&super::root(), &Timeouts::default());
    scratch::remove_process_root();
    outcome.map_err(|failure| anyhow::anyhow!(failure.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{in_child, FakeHttp, Request};

    #[test]
    fn a_braid_configuration_names_its_signing_key() {
        let text = "# SPDX\n\nsigning_key_sk = \"secret\"\nsigning_key_pk = \"MCow+/=\"\nencryption_key = \"e\"\n";
        assert_eq!(braid_signing_key(text).as_deref(), Some("MCow+/="));
        assert_eq!(braid_signing_key("signing_key_sk = \"secret\"\n"), None);
        assert_eq!(braid_signing_key("signing_key_pk = unquoted\n"), None);
    }

    /// From `test_unpublished_or_unreadable_keys_are_not_yet_published` in
    /// scripts/e2e/journeys/test_runtime_client.py.
    #[test]
    fn unpublished_or_unreadable_keys_are_not_yet_published() {
        if !in_child(
            module_path!(),
            "unpublished_or_unreadable_keys_are_not_yet_published",
            &[
                ("AWS_S3_PUBLIC_BUCKET", "public".as_ref()),
                ("AWS_S3_JWKS_CERTS_PATH", "certs.json".as_ref()),
            ],
        ) {
            return;
        }
        let answers: [(u16, &str); 2] = [(404, "missing"), (200, "<html>")];
        for (status, body) in answers {
            let http = FakeHttp::serve(move |_: &Request| (status, body));
            http.point_the_stack_here();
            assert_eq!(
                published_kids().unwrap(),
                BTreeSet::new(),
                "{status} {body}"
            );
        }
        let http = FakeHttp::serve(|_: &Request| (503, ""));
        http.point_the_stack_here();
        assert_eq!(realm_signing_kids().unwrap(), BTreeSet::new());
        let keys =
            json!({"keys": [{"kid": "k1", "use": "sig"}, {"kid": "k2", "use": "enc"}]}).to_string();
        let http = FakeHttp::serve(move |_: &Request| (200, keys.clone()));
        http.point_the_stack_here();
        assert_eq!(
            realm_signing_kids().unwrap(),
            BTreeSet::from(["k1".to_string()])
        );
        assert_eq!(
            http.requests()[0].path,
            "/realms/tenant-tenant/protocol/openid-connect/certs"
        );
    }

    #[allow(clippy::result_large_err, reason = "the grant's own result type")]
    fn refused(code: Json, description: Json) -> Result<Json, Result<PasswordGrantError, Error>> {
        Err(Ok(PasswordGrantError {
            code,
            description,
            message: "api-key-client password grant for admin: refused".into(),
        }))
    }

    /// From `test_the_administrator_is_enrolled_only_when_not_set_up`.
    #[test]
    fn the_administrator_is_enrolled_only_when_not_set_up() {
        let mut enrolled = 0;
        let able = enroll_admin_if_not_set_up(Ok(json!({"access_token": "token"})), || {
            enrolled += 1;
            Ok(true)
        });
        assert!(!able.unwrap());
        assert_eq!(
            enrolled, 0,
            "an administrator who can sign in is not enrolled"
        );
        let not_set_up = refused(json!("invalid_grant"), json!("Account is not fully set up"));
        let done = enroll_admin_if_not_set_up(not_set_up, || {
            enrolled += 1;
            Ok(true)
        });
        assert!(done.unwrap());
        assert_eq!(enrolled, 1);
        let wrong = refused(json!("invalid_grant"), Json::Null);
        let failure = enroll_admin_if_not_set_up(wrong, || {
            enrolled += 1;
            Ok(true)
        })
        .unwrap_err();
        assert!(
            failure.message.starts_with("PasswordGrantError: "),
            "{}",
            failure.message
        );
        assert_eq!(enrolled, 1, "another refusal enrols no one");
    }

    /// The stack's answers up to Hasura, which rejects every tenant token.
    fn stack_that_rejects_tenant_tokens(request: &Request) -> (u16, String) {
        let path = request.path.as_str();
        let body = if path == "/v1/graphql" && request.header("Authorization").is_some() {
            json!({"errors": [{"message": "Could not verify JWT"}]})
        } else if path == "/v1/graphql" {
            json!({"data": {"sequent_backend_tenant": [{"id": "tenant", "slug": "t"}]}})
        } else if path.ends_with("/openid-connect/certs") {
            json!({"keys": [{"kid": "k", "use": "sig"}]})
        } else if path == "/public/certs.json" {
            json!({"keys": [{"kid": "k"}]})
        } else if path.ends_with("/openid-connect/token") {
            json!({"access_token": "token", "expires_in": 300})
        } else if path.contains("/clients?clientId=") {
            json!([{"id": "client"}])
        } else if path.contains("/users?") {
            json!([{"id": "user", "username": "admin"}])
        } else if path.ends_with("/credentials") {
            json!([{"type": "password"}])
        } else if path.contains("/clients/") {
            return (204, String::new());
        } else {
            return (404, format!("unexpected {path}"));
        };
        (200, body.to_string())
    }

    /// From `test_a_hasura_that_rejects_tenant_tokens_asks_run_sh_for_a_restart`, on both
    /// product lines: once the keys are published, a Hasura that keeps rejecting the
    /// administrator's token makes the bootstrap exit 3, before step-cli or bootstrap.json.
    #[test]
    fn a_hasura_that_rejects_tenant_tokens_asks_the_run_script_for_a_restart() {
        assert_eq!(HASURA_RESTART_NEEDED, 3);
        for named in product::PRODUCTS {
            let output = tempfile::tempdir().unwrap();
            if !in_child(
                module_path!(),
                "a_hasura_that_rejects_tenant_tokens_asks_the_run_script_for_a_restart",
                &[
                    ("STEP_E2E_PRODUCT", named.as_ref()),
                    ("STEP_E2E_OUTPUT_DIR", output.path().as_os_str()),
                    ("AWS_S3_PUBLIC_BUCKET", "public".as_ref()),
                    ("AWS_S3_JWKS_CERTS_PATH", "certs.json".as_ref()),
                    ("KEYCLOAK_ADMIN", "keycloak-admin".as_ref()),
                    (
                        "KEYCLOAK_ADMIN_PASSWORD",
                        "synthetic-keycloak-password".as_ref(),
                    ),
                    (
                        "STEP_E2E_BIN_DIR",
                        output.path().join("no-binaries").as_os_str(),
                    ),
                ],
            ) {
                assert!(!output.path().join("bootstrap.json").exists(), "{named}");
                continue;
            }
            let http = FakeHttp::serve(stack_that_rejects_tenant_tokens);
            http.point_the_stack_here();
            let quick = Timeouts {
                tenant: 5,
                keys: 5,
                published: 5,
                hasura: 0,
                tenant_interval: 0.01,
                interval: 0.01,
            };
            let root = crate::libraries::fixtures::repository_root();
            assert_eq!(bootstrap(&root, &quick).unwrap(), HASURA_RESTART_NEEDED);
            let paths: Vec<String> = http.requests().iter().map(|r| r.path.clone()).collect();
            assert!(
                paths.iter().all(|path| !path.contains("/authentication/")),
                "an administrator able to sign in is not enrolled: {paths:?}"
            );
            assert!(
                !paths.iter().any(|path| path.ends_with("/reset-password")),
                "a password already set stays: {paths:?}"
            );
            return;
        }
    }
}
