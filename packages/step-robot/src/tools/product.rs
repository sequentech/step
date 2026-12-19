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

/// What `step-robot product` prints: the product line, or the tag that leaves the other one out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Print {
    Product,
    Exclusion,
}

/// The arguments: none, or `--exclude`; anything else is an error.
fn print_of(args: &[String]) -> std::result::Result<Print, String> {
    match args {
        [] => Ok(Print::Product),
        [only] if only == "--exclude" => Ok(Print::Exclusion),
        _ => Err(format!(
            "unexpected arguments {}\nusage: step-robot product [--exclude]",
            args.join(" ")
        )),
    }
}

/// `step-robot product [--exclude]`.
///
/// # Errors
/// Never: an unknown product prints its error and exits 1, unknown arguments exit 2.
pub fn run(args: &[String]) -> Result<u8> {
    let print = match print_of(args) {
        Ok(print) => print,
        Err(problem) => {
            eprintln!("step-robot product: {problem}");
            return Ok(2);
        }
    };
    let named = match product::product_of(&super::root()) {
        Ok(named) => named,
        Err(error) => {
            eprintln!("{}", error.message);
            return Ok(1);
        }
    };
    match print {
        Print::Exclusion => println!(
            "{}{}",
            product::TAG_PREFIX,
            super::select::other_product(&named)
        ),
        Print::Product => println!("{named}"),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_no_argument_or_exclude_is_accepted() {
        assert_eq!(print_of(&[]), Ok(Print::Product));
        assert_eq!(print_of(&arguments(&["--exclude"])), Ok(Print::Exclusion));
        for wrong in [
            &["--excluded"][..],
            &["--exclude", "--exclude"],
            &["ovcs"],
            &["--exclude", "x"],
        ] {
            assert!(print_of(&arguments(wrong)).is_err(), "{wrong:?}");
        }
        assert_eq!(run(&arguments(&["--bogus"])).unwrap(), 2);
    }
}
