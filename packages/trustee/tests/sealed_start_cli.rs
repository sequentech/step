// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `trustee start` for a trustee whose keys are sealed to the HSM: what it
//! refuses before it logs in or reaches any service.

use std::process::{Command, Output};

const SECRET: &str = "fixture-client-secret";

/// The output of a sealed start with every setting given, after `change`.
fn start(change: impl FnOnce(&mut Command)) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_trustee"));
    command
        .arg("start")
        .env_clear()
        .env("TRUSTEE_KEYS_CUSTODY", "HSM_SEALED")
        .env("B4_URL", "https://board.fixture.invalid")
        .env("TRUSTEE_NAME", "fixture-trustee")
        .env("TRUSTEE_PLATFORM_URL", "https://portal.fixture.invalid")
        .env("TRUSTEE_KEYCLOAK_URL", "https://id.fixture.invalid")
        .env("TRUSTEE_KEYCLOAK_REALM", "fixture-realm")
        .env("TRUSTEE_KEYCLOAK_CLIENT_ID", "fixture-sealed-client")
        .env("TRUSTEE_KEYCLOAK_CLIENT_SECRET", SECRET)
        .env("TRUSTEE_HSM_URL", "https://hsm.fixture.invalid:8443")
        .env("TRUSTEE_HSM_CA_FILE", "hsm-ca.pem")
        .env("TRUSTEE_HSM_CLIENT_CERT_FILE", "cert.pem")
        .env("TRUSTEE_HSM_CLIENT_KEY_FILE", "key.pem");
    // The binary's counters still count when the tests are measured.
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    change(&mut command);
    command.output().unwrap()
}

/// What a start that did not run said, which never holds the secret.
fn refusal(output: &Output) -> String {
    assert!(!output.status.success(), "the runner started");
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!error.contains(SECRET), "{error}");
    error
}

/// The files of the TLS with the HSM service are read first: without them
/// the runner makes no request at all.
#[test]
fn a_sealed_start_stops_at_an_hsm_ca_file_it_cannot_read() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("hsm-ca.pem");
    let error = refusal(&start(|command| {
        command.env("TRUSTEE_HSM_CA_FILE", &missing);
    }));
    assert!(
        error.contains("cannot read the HSM service's CA file"),
        "{error}"
    );
}

#[test]
fn a_sealed_start_refuses_a_password_and_an_unknown_custody() {
    let error = refusal(&start(|command| {
        command.env("TRUSTEE_PASSWORD", "fixture-password");
    }));
    assert!(
        error.contains("TRUSTEE_PASSWORD must not be set"),
        "{error}"
    );

    let error = refusal(&start(|command| {
        command.env("TRUSTEE_KEYS_CUSTODY", "hsm");
    }));
    assert!(error.contains("TRUSTEE_KEYS_CUSTODY must be"), "{error}");
}
