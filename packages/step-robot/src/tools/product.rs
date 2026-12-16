// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot product [--exclude]`: the product line this checkout tests
//! (`STEP_E2E_PRODUCT`, else `scripts/e2e/product`), or with `--exclude` the tag
//! every lane of it leaves out, `product:<the other product>`. Ported from
//! running `scripts/e2e/robot/battery/common/product.py`.

use anyhow::Result;

use crate::libraries::product;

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
