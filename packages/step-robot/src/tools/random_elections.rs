// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot random-elections`: keeps the random elections' records.
//!
//! - `draw --seed N [--product P] [--stack]` prints the election seed N draws
//!   today (with `--stack`, the copy the stack lane runs), as JSON, to pin it
//!   under `scripts/e2e/robot/battery/tally/random-elections/` (a regression
//!   keeps testing what it found whatever the generator draws later).
//! - `fingerprints [--write]` checks the fingerprints of the fixed seeds'
//!   elections on both product lines against
//!   `scripts/e2e/robot/battery/tally/random-fingerprints.json`, or rewrites
//!   the file after an intended change to the generator or the planning model.

use anyhow::{bail, Context, Result};

use crate::libraries::random_election::generate::{generate, Plan};
use crate::libraries::random_election::{
    changed_draws, fingerprint, Fingerprints, SeedList, FINGERPRINTS_FILE,
};

/// The product lines the fingerprints cover.
const PRODUCTS: [&str; 2] = ["ovcs", "release-10.1"];

const USAGE: &str = "usage: step-robot random-elections draw --seed N [--product ovcs|release-10.1] [--stack]\n       step-robot random-elections fingerprints [--write]";

/// The fingerprints of the fixed seeds on every product line.
fn current(root: &std::path::Path, fixed: u64) -> Result<Fingerprints> {
    let mut found = Fingerprints {
        version: 1,
        ..Fingerprints::default()
    };
    for product in PRODUCTS {
        let plan = Plan::load(root, product).map_err(anyhow::Error::msg)?;
        let prints = (1..=fixed)
            .map(|seed| {
                generate(&plan, seed, product)
                    .map(|election| fingerprint(&election))
                    .map_err(anyhow::Error::msg)
            })
            .collect::<Result<Vec<_>>>()?;
        found.products.insert(product.to_string(), prints);
    }
    Ok(found)
}

fn draw(args: &[String]) -> Result<u8> {
    let mut seed = None;
    let mut product = crate::libraries::product::OVCS.to_string();
    let mut for_stack = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--stack" => for_stack = true,
            "--seed" => seed = rest.next().and_then(|value| value.parse::<u64>().ok()),
            "--product" => product = rest.next().cloned().unwrap_or_default(),
            _ => bail!("unexpected argument {arg}\n{USAGE}"),
        }
    }
    let Some(seed) = seed else {
        bail!("--seed N is required\n{USAGE}");
    };
    if !PRODUCTS.contains(&product.as_str()) {
        bail!("unknown product {product}\n{USAGE}");
    }
    let plan = Plan::load(&super::root(), &product).map_err(anyhow::Error::msg)?;
    let mut election = generate(&plan, seed, &product).map_err(anyhow::Error::msg)?;
    if for_stack {
        election = crate::libraries::random_election::stack::for_stack(&election).0;
    }
    println!("{}", serde_json::to_string_pretty(&election)?);
    Ok(0)
}

fn fingerprints(args: &[String]) -> Result<u8> {
    let write = match args {
        [] => false,
        [flag] if flag == "--write" => true,
        _ => bail!("unexpected arguments {}\n{USAGE}", args.join(" ")),
    };
    let root = super::root();
    let list = SeedList::load().map_err(anyhow::Error::msg)?;
    let found = current(&root, list.fixed)?;
    let path = root.join(FINGERPRINTS_FILE);
    if write {
        let text = serde_json::to_string_pretty(&found)? + "\n";
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        println!(
            "Wrote the fingerprints of seeds 1 to {} to {FINGERPRINTS_FILE}.",
            list.fixed
        );
        return Ok(0);
    }
    let recorded = Fingerprints::load().map_err(anyhow::Error::msg)?;
    let mut changed = false;
    for (product, prints) in &found.products {
        let drawn: Vec<(u64, String)> = (1..).zip(prints.iter().cloned()).collect();
        if let Some(message) = changed_draws(&recorded, product, &drawn) {
            eprintln!("{message}");
            changed = true;
        }
    }
    if changed {
        return Ok(1);
    }
    println!("The fixed seeds draw the elections {FINGERPRINTS_FILE} records.");
    Ok(0)
}

/// `step-robot random-elections ...`.
///
/// # Errors
/// When the planning model or a record cannot be read or written.
pub fn run(args: &[String]) -> Result<u8> {
    match args.split_first() {
        Some((command, rest)) if command == "draw" => draw(rest),
        Some((command, rest)) if command == "fingerprints" => fingerprints(rest),
        _ => {
            eprintln!("{USAGE}");
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_commands_print_the_usage() {
        assert_eq!(run(&[]).expect("usage"), 2);
        assert_eq!(run(&["shuffle".to_string()]).expect("usage"), 2);
        assert!(draw(&["--product".to_string(), "ovcs".to_string()]).is_err());
        assert!(fingerprints(&["--force".to_string()]).is_err());
    }
}
