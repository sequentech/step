// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Which product line this checkout tests: `ovcs` or `release-10.1`. Ported from
//! `scripts/e2e/robot/battery/common/product.py`.
//!
//! The battery's stories and libraries are the same files on both product
//! branches. The one line of `scripts/e2e/product` names the branch's product;
//! the `STEP_E2E_PRODUCT` environment variable overrides it. A case only one
//! product supports carries the tag `product:<name>`, and every lane runs with
//! `--exclude product:<the other name>`. Libraries branch on [`product`] only
//! where the products really differ.

use std::path::{Path, PathBuf};

use super::py::{repr_str, value_error};
use crate::library::Failure;

/// The products, in the order error messages list them.
pub const PRODUCTS: [&str; 2] = ["ovcs", "release-10.1"];
/// The OVCS product.
pub const OVCS: &str = "ovcs";
/// The prefix of a product tag.
pub const TAG_PREFIX: &str = "product:";
/// The variable that overrides the product file.
pub const VARIABLE: &str = "STEP_E2E_PRODUCT";

/// `scripts/e2e/product`, relative to the working directory (shown absolute, as
/// Python's resolved path).
pub fn file() -> PathBuf {
    let relative = Path::new("scripts/e2e/product");
    std::env::current_dir().map_or_else(|_| relative.to_path_buf(), |cwd| cwd.join(relative))
}

/// Python's `str(OSError)`: `[Errno 2] No such file or directory: '/path'`.
fn os_error_text(error: &std::io::Error, path: &Path) -> String {
    let text = error.to_string();
    let reason = text
        .rsplit_once(" (os error ")
        .map_or(text.as_str(), |(reason, _)| reason);
    match error.raw_os_error() {
        Some(code) => format!(
            "[Errno {code}] {reason}: {}",
            repr_str(&path.display().to_string())
        ),
        None => reason.to_string(),
    }
}

/// The product named by `variable` (the environment value) or else by the file.
fn resolve(variable: Option<String>, path: &Path) -> Result<String, Failure> {
    let mut value = variable.unwrap_or_default().trim().to_string();
    let mut source = VARIABLE.to_string();
    if value.is_empty() {
        source = path.display().to_string();
        value = std::fs::read_to_string(path)
            .map_err(|error| {
                value_error(format!(
                    "No product: {VARIABLE} is unset and {} is unreadable ({})",
                    path.display(),
                    os_error_text(&error, path)
                ))
            })?
            .trim()
            .to_string();
    }
    if !PRODUCTS.contains(&value.as_str()) {
        return Err(value_error(format!(
            "Unknown product {} in {source}; expected one of {}",
            repr_str(&value),
            PRODUCTS.join(", ")
        )));
    }
    Ok(value)
}

/// The product under test: `STEP_E2E_PRODUCT` when set, otherwise `scripts/e2e/product`.
///
/// # Errors
/// `ValueError` when neither names a known product.
pub fn product() -> Result<String, Failure> {
    resolve(std::env::var(VARIABLE).ok(), &file())
}

/// The product under test of the checkout at `root`: `STEP_E2E_PRODUCT` when set,
/// otherwise its `scripts/e2e/product` (the battery tools read the file of their own checkout).
///
/// # Errors
/// `ValueError` when neither names a known product.
pub fn product_of(root: &Path) -> Result<String, Failure> {
    resolve(
        std::env::var(VARIABLE).ok(),
        &root.join("scripts/e2e/product"),
    )
}

/// Whether the product under test is OVCS.
///
/// # Errors
/// See [`product`].
pub fn is_ovcs() -> Result<bool, Failure> {
    Ok(product()? == OVCS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_and_is_trimmed() {
        let missing = Path::new("/nonexistent/product");
        assert_eq!(
            resolve(Some(" release-10.1\n".into()), missing).ok(),
            Some("release-10.1".into())
        );
        assert_eq!(
            resolve(Some("ovcs".into()), missing).ok(),
            Some("ovcs".into())
        );
    }

    #[test]
    fn the_file_names_the_product_when_the_variable_is_empty() {
        let directory = std::env::temp_dir().join(format!("step-robot-product-{}", py_tag()));
        std::fs::create_dir_all(&directory).expect("directory");
        let path = directory.join("product");
        std::fs::write(&path, "release-10.1\n").expect("file");
        assert_eq!(
            resolve(Some("  ".into()), &path).ok(),
            Some("release-10.1".into())
        );
        std::fs::write(&path, "10.1\n").expect("file");
        let error = resolve(None, &path).expect_err("unknown product");
        assert_eq!(
            error.message,
            format!(
                "ValueError: Unknown product '10.1' in {}; expected one of ovcs, release-10.1",
                path.display()
            )
        );
        std::fs::remove_dir_all(&directory).expect("cleanup");
    }

    #[test]
    fn unknown_and_unreadable_products_are_refused_as_python_does() {
        let error = resolve(Some("main".into()), Path::new("/x")).expect_err("unknown");
        assert_eq!(
            error.message,
            "ValueError: Unknown product 'main' in STEP_E2E_PRODUCT; expected one of ovcs, release-10.1"
        );
        let missing = Path::new("/nonexistent/scripts/e2e/product");
        let error = resolve(None, missing).expect_err("unreadable");
        assert_eq!(
            error.message,
            "ValueError: No product: STEP_E2E_PRODUCT is unset and /nonexistent/scripts/e2e/product \
             is unreadable ([Errno 2] No such file or directory: '/nonexistent/scripts/e2e/product')"
        );
    }

    fn py_tag() -> String {
        super::super::py::uuid_hex(12)
    }
}
