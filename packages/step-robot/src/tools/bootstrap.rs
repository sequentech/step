// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot bootstrap`: waits for a fresh stack's super tenant, then
//! prepares its administrator and trustees, from inside the Compose network
//! (the driver service), as each product line's journeys bootstrap did.
//!
//! Exit status 0 means ready; 3 means the tenant realm's keys are published
//! but Hasura still rejects tenant tokens, and the run script restarts
//! graphql-engine once and bootstraps again; any other failure exits 1.
//!
//! Both product lines give the generated `api-key-client` the stack's
//! synthetic secret, give the administrator its password, enrol its email
//! code when its line's bootstrap did ([`admin_needs_enrolment`]), through the
//! authenticator's own test mode, and point a step-cli session at the stack.
//! The test mode is switched on only once the administrator's password is
//! known to be right, and back at once when the login ends or SIGINT or
//! SIGTERM arrives. They differ in the enrolment's decision and the trustees:
//! - OVCS enrols the administrator unless it has a `message-otp` credential;
//!   release 10.1 tries its password grant first and enrols it only when
//!   Keycloak answers "Account is not fully set up";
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
    self, env, env_or_empty, http_get, poll_until, tenant_id, tenant_realm, wait_until, Error,
    Hasura, Keycloak, StepCli, WaitFailure,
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

/// `Some(value)` when `value` is not empty: an empty set of keys is none yet.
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

/// SIGINT and SIGTERM held off while the authenticator is in test mode, so an interrupted
/// bootstrap still switches it back, then ends as the signal would have ended it.
pub mod interruption {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::sync::{Arc, OnceLock};

    use signal_hook::consts::{SIGINT, SIGTERM};

    /// The handlers' state: whether a signal ends the process at once, and which arrived.
    struct Flags {
        armed: Arc<AtomicBool>,
        received: Vec<(i32, Arc<AtomicBool>)>,
        held_off: AtomicI32,
    }

    static FLAGS: OnceLock<Flags> = OnceLock::new();

    /// Installs the handlers: until [`deferred`] runs, SIGINT and SIGTERM end the process as
    /// before.
    ///
    /// # Errors
    /// When a handler cannot be registered.
    pub fn install() -> std::io::Result<()> {
        if FLAGS.get().is_some() {
            return Ok(());
        }
        let armed = Arc::new(AtomicBool::new(true));
        let mut received = Vec::new();
        for signal in [SIGINT, SIGTERM] {
            let flag = Arc::new(AtomicBool::new(false));
            signal_hook::flag::register(signal, Arc::clone(&flag))?;
            signal_hook::flag::register_conditional_default(signal, Arc::clone(&armed))?;
            received.push((signal, flag));
        }
        let _ = FLAGS.set(Flags {
            armed,
            received,
            held_off: AtomicI32::new(0),
        });
        Ok(())
    }

    /// Runs `work` with SIGINT and SIGTERM held off (once installed); `Some(signal)` when one
    /// arrived meanwhile.
    pub fn deferred<T>(work: impl FnOnce() -> T) -> (T, Option<i32>) {
        let Some(flags) = FLAGS.get() else {
            return (work(), None);
        };
        for (_, flag) in &flags.received {
            flag.store(false, Ordering::SeqCst);
        }
        flags.armed.store(false, Ordering::SeqCst);
        let result = work();
        flags.armed.store(true, Ordering::SeqCst);
        let signal = flags
            .received
            .iter()
            .find(|(_, flag)| flag.load(Ordering::SeqCst))
            .map(|(signal, _)| *signal);
        if let Some(signal) = signal {
            flags.held_off.store(signal, Ordering::SeqCst);
        }
        (result, signal)
    }

    /// The signal that arrived since [`deferred`] began holding them off, if any: work that may
    /// block (a browser login) stops waiting when one did.
    pub fn received() -> Option<i32> {
        FLAGS
            .get()?
            .received
            .iter()
            .find(|(_, flag)| flag.load(Ordering::SeqCst))
            .map(|(signal, _)| *signal)
    }

    /// The signal [`deferred`] held off, if any.
    pub fn held_off() -> Option<i32> {
        let signal = FLAGS.get()?.held_off.load(Ordering::SeqCst);
        (signal != 0).then_some(signal)
    }

    /// Ends the process as `signal` would have, had it not been held off.
    pub fn resume(signal: i32) -> ! {
        let _ = signal_hook::low_level::emulate_default_handler(signal);
        std::process::exit(128 + signal)
    }
}

/// The browser login of `username`, run aside so that a SIGINT or SIGTERM ends the wait for it
/// at once: `None` when one arrived first, the login abandoned.
fn login_unless_interrupted(
    realm: &str,
    username: &str,
    password: &str,
    code: &str,
) -> Option<Result<Json, Error>> {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let (sender, receiver) = channel();
    let (realm, user, password, code) = (
        realm.to_string(),
        username.to_string(),
        password.to_string(),
        code.to_string(),
    );
    std::thread::spawn(move || {
        let _ = sender.send(Keycloak::browser_login(
            &realm,
            "admin-portal",
            "http://127.0.0.1:3002/",
            &user,
            &password,
            Some(&code),
        ));
    });
    loop {
        if interruption::received().is_some() {
            return None;
        }
        match receiver.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(login) => return Some(login),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Some(Err(Error::Fail(Failure::fail(format!(
                    "The browser login of {username} ended without an answer"
                )))))
            }
        }
    }
}

/// Completes a seeded platform account's first login, as an operator would, unless it has a
/// message-otp credential: tenants require two-factor enrolment, and a password grant fails
/// with "Account is not fully set up" until it is done. One browser login passes the email
/// code step through the authenticator's own test mode, which records the message-otp
/// credential. The mode is switched back as soon as the login ends, or at once when SIGINT or
/// SIGTERM arrives (the login is abandoned), the signal held off until it is; the failure then
/// says whether switching it back succeeded. False when the account was already enrolled.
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
    let realm = tenant_realm()?;
    let (outcome, signal) = interruption::deferred(|| {
        put_config(keycloak, &config)?;
        let login = if interruption::received().is_some() {
            None
        } else {
            login_unless_interrupted(&realm, username, password, &code)
        };
        if let Some(settings) = config.get_mut("config").and_then(Json::as_object_mut) {
            settings.insert("test-mode".into(), original.clone());
        }
        let restored = put_config(keycloak, &config);
        Ok::<_, Failure>((login, restored))
    });
    let (login, restored) = outcome?;
    let restored = restored.map_err(|failure| {
        format!(
            "switching the authenticator's test mode back failed ({}): set its test-mode to {} in the tenant realm by hand",
            failure.message,
            py::str(&original)
        )
    });
    if let Some(signal) = signal {
        return Err(Failure::fail(format!(
            "Interrupted by signal {signal} while enrolling {username}; {}",
            restored
                .err()
                .unwrap_or_else(|| "the authenticator's test mode was switched back".into())
        )));
    }
    match (login, restored) {
        (Some(Ok(_)), Ok(())) => {}
        (Some(Err(error)), Ok(())) => return Err(error.into()),
        (Some(Err(error)), Err(restore)) => {
            return Err(Failure::fail(format!(
                "{}; {restore}",
                Failure::from(error).message
            )))
        }
        (_, Err(restore)) => return Err(Failure::fail(format!("Enrolling {username}: {restore}"))),
        (None, Ok(())) => {
            return Err(Failure::fail(format!(
                "Enrolling {username} was interrupted"
            )))
        }
    }
    let credentials = credentials(keycloak, &path)?;
    if !has_credential(&credentials, "message-otp") {
        return Err(py::assertion(format!(
            "Login for {username} did not enroll a message-otp credential: {}",
            py::repr(&credentials)
        )));
    }
    Ok(true)
}

/// Whether the administrator's email-code enrolment is due, as its product line's journeys
/// bootstrap decided, and only once its password is known to be right, so that wrong
/// credentials fail here and never switch the authenticator's test mode on.
///
/// Both lines ask for the administrator's password grant through the API key client, and
/// retry it while Keycloak cannot be reached, as the bootstrap's other waits do:
/// - release 10.1's bootstrap enrolled only when that grant failed with "Account is not fully
///   set up"; a grant that succeeds needs no enrolment;
/// - OVCS's bootstrap enrolled unless the account has a message-otp credential, whatever the
///   grant answers ([`enroll_mfa`] decides).
///
/// On both, any other refusal (wrong credentials, a disabled account, a wrong client secret,
/// whatever its code) fails before the enrolment.
fn admin_needs_enrolment(ovcs: bool, timeouts: &Timeouts) -> Result<bool, Failure> {
    let (realm, username, password, secret) = (
        tenant_realm()?,
        env("ADMIN_USERNAME")?,
        env("ADMIN_PASSWORD")?,
        env("API_KEY_CLIENT_SECRET")?,
    );
    // `None` when granted, else the refusal; a transport failure is retried.
    let refusal = wait(
        "the administrator's password grant",
        || match Keycloak::password_grant(
            &realm,
            "api-key-client",
            &username,
            &password,
            Some(&secret),
        ) {
            Ok(_) => Ok(Some(None)),
            Err(Ok(refused)) => Ok(Some(Some(refused))),
            Err(Err(error)) => Err(error),
        },
        timeouts.keys,
        timeouts.interval,
    )?;
    match refusal {
        None => Ok(ovcs),
        Some(refused)
            if refused.code == json!("invalid_grant")
                && refused.description == json!("Account is not fully set up") =>
        {
            Ok(true)
        }
        Some(refused) => Err(Failure::fail(format!(
            "{}; the administrator was not enrolled and the authenticator's test mode was left as it was",
            refused.message
        ))),
    }
}

/// The administrator's token through the API key client, the one step-cli uses; a transport
/// failure stays one, so the wait retries it.
fn admin_token() -> Result<String, Error> {
    let body = Keycloak::grant(
        &tenant_realm()?,
        "api-key-client",
        &env("ADMIN_USERNAME")?,
        &env("ADMIN_PASSWORD")?,
        Some(&env("API_KEY_CLIENT_SECRET")?),
    )?;
    Ok(py::str(py::at(&body, "access_token")?))
}

/// Whether Hasura accepts an administrator token and shows it this tenant alone; `None`
/// while it reports errors.
fn hasura_accepts_admin_token() -> Result<Option<()>, Error> {
    let token = admin_token()?;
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

/// Release 10.1: the top-level `signing_key_pk` string of a Braid trustee's TOML
/// configuration.
pub fn braid_signing_key(text: &str) -> Option<String> {
    let table: toml::Table = text.parse().ok()?;
    table.get("signing_key_pk")?.as_str().map(str::to_string)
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

/// What waiting for Hasura to accept the administrator's token found.
#[derive(Debug, PartialEq, Eq)]
enum HasuraTokens {
    /// It accepts them.
    Accepted,
    /// It still rejected them (or the grant could not be reached) when the wait timed out:
    /// the run script restarts graphql-engine. The wait's message.
    StillRejected(String),
}

/// Waits for Hasura to accept an administrator token; only the wait's own timeout, not a
/// failure that reads like one, asks for a restart.
fn wait_for_hasura(timeouts: &Timeouts) -> Result<HasuraTokens, Failure> {
    match poll_until(
        &mut Unbounded,
        "Hasura to accept an administrator token",
        |_| hasura_accepts_admin_token(),
        timeouts.hasura,
        timeouts.interval,
    ) {
        Ok(()) => Ok(HasuraTokens::Accepted),
        Err(WaitFailure::TimedOut(failure)) => Ok(HasuraTokens::StillRejected(failure.message)),
        Err(WaitFailure::Failed(failure)) => Err(failure),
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
    let enrolled = admin_needs_enrolment(ovcs, timeouts)?
        && enroll_mfa(
            &mut keycloak,
            &env("ADMIN_USERNAME")?,
            &env("ADMIN_PASSWORD")?,
        )?;
    marks.mark(match (enrolled, ovcs) {
        (true, _) => "administrator enrolled",
        (false, true) => "administrator already enrolled",
        (false, false) => "administrator already able to sign in",
    });
    if let HasuraTokens::StillRejected(message) = wait_for_hasura(timeouts)? {
        println!("bootstrap: {message}");
        return Ok(HASURA_RESTART_NEEDED);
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
    interruption::install()?;
    let outcome = bootstrap(&super::root(), &Timeouts::default());
    scratch::remove_process_root();
    if let Some(signal) = interruption::held_off() {
        if let Err(failure) = &outcome {
            eprintln!("step-robot bootstrap: {}", failure.message);
        }
        interruption::resume(signal);
    }
    outcome.map_err(|failure| anyhow::anyhow!(failure.message))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::test_support::{in_child, FakeHttp, Request};

    #[test]
    fn a_braid_configuration_names_its_signing_key() {
        let text = "# SPDX\n\nsigning_key_sk = \"secret\"\nsigning_key_pk = \"MCow+/=\"\nencryption_key = \"e\"\n";
        assert_eq!(braid_signing_key(text).as_deref(), Some("MCow+/="));
        assert_eq!(braid_signing_key("signing_key_sk = \"secret\"\n"), None);
        assert_eq!(braid_signing_key("signing_key_pk = unquoted\n"), None);
    }

    /// The keys a realm has not published yet, or that cannot be read, are not published.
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

    /// The environment of a child test that talks to a fake stack.
    fn stack_environment(output: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
        vec![
            ("STEP_E2E_OUTPUT_DIR", output.as_os_str().to_owned()),
            ("AWS_S3_PUBLIC_BUCKET", "public".into()),
            ("AWS_S3_JWKS_CERTS_PATH", "certs.json".into()),
            ("KEYCLOAK_ADMIN", "keycloak-admin".into()),
            (
                "KEYCLOAK_ADMIN_PASSWORD",
                "synthetic-keycloak-password".into(),
            ),
            (
                "STEP_E2E_BIN_DIR",
                output.join("no-binaries").into_os_string(),
            ),
        ]
    }

    fn in_stack_child(test: &str, output: &Path, extra: &[(&str, &OsStr)]) -> bool {
        let environment = stack_environment(output);
        let mut env: Vec<(&str, &OsStr)> = environment
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        env.extend_from_slice(extra);
        in_child(module_path!(), test, &env)
    }

    /// The stack's answers up to Hasura, which rejects every tenant token; the administrator
    /// has the `credentials` given, and every password grant succeeds.
    fn stack_that_rejects_tenant_tokens(
        credentials: Json,
    ) -> impl Fn(&Request) -> (u16, String) + Send + Sync + 'static {
        stack_answering_the_admin_grant(
            credentials,
            200,
            json!({"access_token": "token", "expires_in": 300}),
        )
    }

    /// As [`stack_that_rejects_tenant_tokens`], the tenant realm's password grants answered
    /// with `status` and `grant`.
    fn stack_answering_the_admin_grant(
        credentials: Json,
        status: u16,
        grant: Json,
    ) -> impl Fn(&Request) -> (u16, String) + Send + Sync + 'static {
        move |request: &Request| {
            let path = request.path.as_str();
            if path == "/realms/tenant-tenant/protocol/openid-connect/token" {
                return (status, grant.to_string());
            }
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
                credentials.clone()
            } else if path.contains("/clients/") {
                return (204, String::new());
            } else {
                return (404, format!("unexpected {path}"));
            };
            (200, body.to_string())
        }
    }

    fn quick() -> Timeouts {
        Timeouts {
            tenant: 5,
            keys: 5,
            published: 5,
            hasura: 0,
            tenant_interval: 0.01,
            interval: 0.01,
        }
    }

    /// From `test_a_hasura_that_rejects_tenant_tokens_asks_run_sh_for_a_restart`, on both
    /// product lines: once the keys are published, a Hasura that keeps rejecting the
    /// administrator's token makes the bootstrap exit 3, before step-cli or bootstrap.json.
    #[test]
    fn a_hasura_that_rejects_tenant_tokens_asks_the_run_script_for_a_restart() {
        assert_eq!(HASURA_RESTART_NEEDED, 3);
        for named in product::PRODUCTS {
            let output = tempfile::tempdir().unwrap();
            if !in_stack_child(
                "a_hasura_that_rejects_tenant_tokens_asks_the_run_script_for_a_restart",
                output.path(),
                &[("STEP_E2E_PRODUCT", named.as_ref())],
            ) {
                assert!(!output.path().join("bootstrap.json").exists(), "{named}");
                continue;
            }
            let enrolled = json!([{"type": "password"}, {"type": "message-otp"}]);
            let http = FakeHttp::serve(stack_that_rejects_tenant_tokens(enrolled));
            http.point_the_stack_here();
            let root = crate::libraries::fixtures::repository_root();
            assert_eq!(bootstrap(&root, &quick()).unwrap(), HASURA_RESTART_NEEDED);
            let paths: Vec<String> = http.requests().iter().map(|r| r.path.clone()).collect();
            assert!(
                paths.iter().all(|path| !path.contains("/authentication/")),
                "an enrolled administrator is not enrolled again: {paths:?}"
            );
            assert!(
                !paths.iter().any(|path| path.ends_with("/reset-password")),
                "a password already set stays: {paths:?}"
            );
            return;
        }
    }

    /// The paths a bootstrap against `stack` asked for, and its outcome.
    fn bootstrap_paths(
        stack: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static,
    ) -> (Vec<String>, Result<u8, Failure>) {
        let http = FakeHttp::serve(stack);
        http.point_the_stack_here();
        let root = crate::libraries::fixtures::repository_root();
        let outcome = bootstrap(&root, &quick());
        let paths = http
            .requests()
            .iter()
            .map(|request| request.path.clone())
            .collect();
        (paths, outcome)
    }

    /// The administrator's profile, which only the enrolment's PUT asks for by this path.
    const PROFILE: &str = "/admin/realms/tenant-tenant/users/user";

    /// Review round 8, as OVCS's journeys bootstrap (`enroll_admin_mfa` called `enroll_mfa`):
    /// the administrator is enrolled unless it has a message-otp credential, even when its
    /// password grant already succeeds.
    #[test]
    fn ovcs_enrols_the_administrator_unless_it_has_an_email_code_credential() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "ovcs_enrols_the_administrator_unless_it_has_an_email_code_credential",
            output.path(),
            &[("STEP_E2E_PRODUCT", "ovcs".as_ref())],
        ) {
            return;
        }
        // The fake has no authentication flow: the enrolment it starts cannot finish.
        let (paths, outcome) = bootstrap_paths(stack_that_rejects_tenant_tokens(
            json!([{"type": "password"}]),
        ));
        assert!(
            paths.iter().any(|path| path == PROFILE),
            "the enrolment completes the profile first: {paths:?} ({:?})",
            outcome.map_err(|failure| failure.message)
        );
    }

    /// Review round 8, as release 10.1's journeys bootstrap (`enroll_admin_mfa` tried the
    /// administrator's grant first): a grant that succeeds needs no enrolment, even without a
    /// message-otp credential; one refused with "Account is not fully set up" starts it.
    #[test]
    fn release_10_1_enrols_the_administrator_only_when_its_grant_asks_for_it() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "release_10_1_enrols_the_administrator_only_when_its_grant_asks_for_it",
            output.path(),
            &[("STEP_E2E_PRODUCT", "release-10.1".as_ref())],
        ) {
            return;
        }
        let (paths, outcome) = bootstrap_paths(stack_that_rejects_tenant_tokens(
            json!([{"type": "password"}]),
        ));
        assert_eq!(
            outcome.map_err(|failure| failure.message),
            Ok(HASURA_RESTART_NEEDED)
        );
        assert!(
            !paths
                .iter()
                .any(|path| path == PROFILE || path.contains("/authentication/")),
            "an administrator who can sign in is not enrolled: {paths:?}"
        );
        let (paths, outcome) = bootstrap_paths(stack_answering_the_admin_grant(
            json!([{"type": "password"}]),
            400,
            json!({"error": "invalid_grant", "error_description": "Account is not fully set up"}),
        ));
        assert!(
            paths.iter().any(|path| path == PROFILE),
            "the enrolment completes the profile first: {paths:?} ({:?})",
            outcome.map_err(|failure| failure.message)
        );
    }

    /// Review round 9: on OVCS a grant refused with another code than `invalid_grant` (a wrong
    /// client secret) enrolled the administrator anyway; it fails first, as on 10.1.
    #[test]
    fn a_grant_refused_for_any_other_reason_never_switches_the_test_mode_on() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "a_grant_refused_for_any_other_reason_never_switches_the_test_mode_on",
            output.path(),
            &[("STEP_E2E_PRODUCT", "ovcs".as_ref())],
        ) {
            return;
        }
        let (paths, outcome) = bootstrap_paths(stack_answering_the_admin_grant(
            json!([{"type": "password"}]),
            401,
            json!({"error": "unauthorized_client", "error_description": "Invalid client or Invalid client credentials"}),
        ));
        let failure = outcome.unwrap_err();
        assert!(
            failure.message.contains("Invalid client")
                && failure.message.contains("test mode was left as it was"),
            "{}",
            failure.message
        );
        assert!(
            !paths
                .iter()
                .any(|path| path == PROFILE || path.contains("/authentication/")),
            "{paths:?}"
        );
    }

    /// Review round 9: a Keycloak that cannot be reached is waited for, as the bootstrap's other
    /// calls wait, not taken for a refusal at the first attempt.
    #[test]
    fn an_unreachable_admin_grant_is_retried_until_the_wait_times_out() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "an_unreachable_admin_grant_is_retried_until_the_wait_times_out",
            output.path(),
            &[],
        ) {
            return;
        }
        let http = FakeHttp::serve(stack_that_rejects_tenant_tokens(json!([])));
        http.point_the_stack_here();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let unreachable = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        std::env::set_var("KEYCLOAK_URL", &unreachable);
        let timeouts = Timeouts {
            keys: 1,
            interval: 0.05,
            ..quick()
        };
        let started = Instant::now();
        let failure = admin_needs_enrolment(true, &timeouts).unwrap_err();
        assert!(
            failure.message.starts_with(
                "TimeoutError: Timed out after 1s waiting for the administrator's password grant"
            ),
            "{}",
            failure.message
        );
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
    }

    /// Review round 8: with wrong administrator credentials, neither line switches the
    /// authenticator's test mode on: the bootstrap fails on the grant first.
    #[test]
    fn wrong_admin_credentials_never_switch_the_test_mode_on() {
        for named in product::PRODUCTS {
            let output = tempfile::tempdir().unwrap();
            if !in_stack_child(
                "wrong_admin_credentials_never_switch_the_test_mode_on",
                output.path(),
                &[("STEP_E2E_PRODUCT", named.as_ref())],
            ) {
                continue;
            }
            let (paths, outcome) = bootstrap_paths(stack_answering_the_admin_grant(
                json!([{"type": "password"}]),
                401,
                json!({"error": "invalid_grant", "error_description": "Invalid user credentials"}),
            ));
            let failure = outcome.unwrap_err();
            assert!(
                failure.message.contains("Invalid user credentials")
                    && failure.message.contains("test mode was left as it was"),
                "{}",
                failure.message
            );
            assert!(
                !paths
                    .iter()
                    .any(|path| path == PROFILE || path.contains("/authentication/")),
                "{paths:?}"
            );
            return;
        }
    }

    /// Review round 7: the journeys' wait kept polling through a transport error from the administrator's
    /// grant; so does this one, until the wait times out and asks for a restart.
    #[test]
    fn an_unreachable_token_grant_is_retried_until_the_wait_times_out() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "an_unreachable_token_grant_is_retried_until_the_wait_times_out",
            output.path(),
            &[],
        ) {
            return;
        }
        let http = FakeHttp::serve(stack_that_rejects_tenant_tokens(json!([])));
        http.point_the_stack_here();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let unreachable = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        std::env::set_var("KEYCLOAK_URL", &unreachable);
        let timeouts = Timeouts {
            hasura: 1,
            interval: 0.05,
            ..quick()
        };
        let HasuraTokens::StillRejected(message) = wait_for_hasura(&timeouts).unwrap() else {
            panic!("an unreachable grant is no acceptance");
        };
        assert!(
            message.starts_with("TimeoutError: Timed out after 1s waiting for Hasura"),
            "{message}"
        );
        assert!(message.contains("last error: "), "{message}");
        assert!(
            http.requests().is_empty(),
            "Hasura is not asked without a token"
        );
    }

    /// The tenant realm's email-code authenticator in a fake Keycloak that answers the
    /// browser login with `login`, records every configuration it is given and answers the
    /// one that switches the test mode back with `restore`.
    fn keycloak_with_email_codes(
        login: impl Fn() -> (u16, String) + Send + Sync + 'static,
        restore: u16,
    ) -> FakeHttp {
        FakeHttp::serve(move |request: &Request| {
            let path = request.path.as_str();
            let body = if path.ends_with("/openid-connect/token") {
                json!({"access_token": "token", "expires_in": 300})
            } else if path.contains("/openid-connect/auth") {
                return login();
            } else if path.contains("/users?") {
                json!([{"id": "user", "username": "admin", "email": "a@example.invalid",
                        "firstName": "A", "lastName": "E2E"}])
            } else if path.ends_with("/credentials") {
                json!([{"type": "password"}])
            } else if path == "/admin/realms/tenant-tenant" {
                json!({"browserFlow": "browser"})
            } else if path.ends_with("/flows/browser/executions") {
                json!([
                    {"authenticationFlow": true, "displayName": "Email Message OTP Subflow"},
                    {"providerId": "message-otp-authenticator", "authenticationConfig": "cfg"}
                ])
            } else if path.ends_with("/authentication/config/cfg") && !request.json().is_null() {
                if request.json()["config"]["test-mode"] == json!("false") {
                    return (restore, String::new());
                }
                return (204, String::new());
            } else if path.ends_with("/authentication/config/cfg") {
                json!({"id": "cfg", "config": {"test-mode": "false", "test-mode-code": "654321"}})
            } else {
                return (404, format!("unexpected {path}"));
            };
            (200, body.to_string())
        })
    }

    /// The test modes the email-code authenticator was given, in order.
    fn test_modes(http: &FakeHttp) -> Vec<Json> {
        http.requests()
            .iter()
            .filter(|request| request.path.ends_with("/authentication/config/cfg"))
            .map(Request::json)
            .filter(|config| !config.is_null())
            .map(|config| config["config"]["test-mode"].clone())
            .collect()
    }

    /// Review round 7: a SIGINT while the authenticator is in test mode still switches the mode
    /// back, then the enrolment fails as interrupted (and `run` ends the process as the signal
    /// would have). Review round 8: the login no longer holds the signal until it answers: the
    /// mode is switched back at once, the login abandoned.
    #[test]
    fn an_interrupted_enrolment_still_switches_the_test_mode_back() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "an_interrupted_enrolment_still_switches_the_test_mode_back",
            output.path(),
            &[],
        ) {
            return;
        }
        interruption::install().unwrap();
        let http = keycloak_with_email_codes(
            || {
                signal_hook::low_level::raise(signal_hook::consts::SIGINT).unwrap();
                std::thread::sleep(std::time::Duration::from_secs(20));
                (500, "interrupted".into())
            },
            204,
        );
        http.point_the_stack_here();
        let mut keycloak = Keycloak::new();
        let started = Instant::now();
        let failure = enroll_mfa(&mut keycloak, "admin", "synthetic-admin-password").unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the enrolment waited for the login: {:?}",
            started.elapsed()
        );
        assert_eq!(
            failure.message,
            "Interrupted by signal 2 while enrolling admin; the authenticator's test mode was switched back"
        );
        assert_eq!(interruption::held_off(), Some(signal_hook::consts::SIGINT));
        assert_eq!(test_modes(&http), [json!("true"), json!("false")]);
    }

    /// Review round 8: an interrupted enrolment whose switch back fails says so, and how to
    /// switch it back by hand.
    #[test]
    fn an_interrupted_enrolment_says_when_the_test_mode_could_not_be_switched_back() {
        let output = tempfile::tempdir().unwrap();
        if !in_stack_child(
            "an_interrupted_enrolment_says_when_the_test_mode_could_not_be_switched_back",
            output.path(),
            &[],
        ) {
            return;
        }
        interruption::install().unwrap();
        let http = keycloak_with_email_codes(
            || {
                signal_hook::low_level::raise(signal_hook::consts::SIGTERM).unwrap();
                (500, "interrupted".into())
            },
            500,
        );
        http.point_the_stack_here();
        let mut keycloak = Keycloak::new();
        let failure = enroll_mfa(&mut keycloak, "admin", "synthetic-admin-password").unwrap_err();
        assert!(
            failure
                .message
                .starts_with("Interrupted by signal 15 while enrolling admin; switching the authenticator's test mode back failed"),
            "{}",
            failure.message
        );
        assert!(
            failure.message.contains("set its test-mode to false"),
            "{}",
            failure.message
        );
        assert_eq!(test_modes(&http), [json!("true"), json!("false")]);
    }

    /// Review round 7: the key is read as TOML, so a comment, a literal string or a nested
    /// table's key reads as Braid reads it.
    #[test]
    fn a_braid_configuration_names_its_signing_key_as_toml_reads_it() {
        let commented = "signing_key_pk = \"MCow+/=\" # the public half\n";
        assert_eq!(braid_signing_key(commented).as_deref(), Some("MCow+/="));
        let literal = "signing_key_pk = 'MCow\\x'\n";
        assert_eq!(braid_signing_key(literal).as_deref(), Some("MCow\\x"));
        let nested = "[other]\nsigning_key_pk = \"not this\"\n";
        assert_eq!(braid_signing_key(nested), None);
        for name in TRUSTEES {
            let path = crate::libraries::fixtures::repository_root()
                .join(format!("packages/braid/scripts/{name}.toml"));
            if let Ok(text) = std::fs::read_to_string(&path) {
                assert!(braid_signing_key(&text).is_some(), "{}", path.display());
            }
        }
    }
}
