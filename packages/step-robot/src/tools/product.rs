// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot product [--exclude]`: the product line this checkout tests
//! (`STEP_E2E_PRODUCT`, else `scripts/e2e/product`), or with `--exclude` the tag
//! every lane of it leaves out, `product:<the other product>`. Ported from
//! running `scripts/e2e/robot/battery/common/product.py`.

use anyhow::Result;

use crate::libraries::product;

/// The battery runner of a product line, from the checkout root: `run-battery.sh` on OVCS,
/// `run.sh` on release 10.1.
pub fn runner_script(named: &str) -> &'static str {
    if named == "release-10.1" {
        "scripts/e2e/run.sh"
    } else {
        "scripts/e2e/run-battery.sh"
    }
}

/// The command that runs the battery on a product line, ahead of its lane options.
pub fn runner_command(named: &str) -> &'static str {
    if named == "release-10.1" {
        "scripts/e2e/run.sh --suite robot"
    } else {
        "scripts/e2e/run-battery.sh"
    }
}

/// `step-robot product ARGS...`.
///
/// # Errors
/// Never: an unknown product prints its error and exits 1.
pub fn run(args: &[String]) -> Result<u8> {
    let named = match product::product_of(&super::root()) {
        Ok(named) => named,
        Err(error) => {
            eprintln!("{}", error.message);
            return Ok(1);
        }
    };
    if args == ["--exclude"] {
        println!(
            "{}{}",
            product::TAG_PREFIX,
            super::select::other_product(&named)
        );
    } else {
        println!("{named}");
    }
    Ok(0)
}
