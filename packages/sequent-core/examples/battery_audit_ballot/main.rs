// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Test support for the Robot ballot battery
//! (`scripts/e2e/robot/battery/ballot`): publish a ballot style, encrypt,
//! open, decrypt and decode ballots with the platform's own code. One JSON
//! request on stdin or `--in FILE`, one JSON response in `--out FILE`.
//!
//! cargo build --locked -p sequent-core --features default_features,areas \
//!     --example battery_audit_ballot

#[cfg(feature = "default_features")]
mod audit;

#[cfg(feature = "default_features")]
fn main() {
    audit::main();
}

#[cfg(not(feature = "default_features"))]
fn main() {
    eprintln!("battery_audit_ballot needs --features default_features");
    std::process::exit(2);
}
