// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Result;
use fs_extra::dir::{self, CopyOptions};
use std::{fs, path::Path};
use tracing::{info, instrument};

#[instrument(skip_all)]
pub fn list_files(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            info!("Directory: {}", path.display());
            list_files(&path)?;
        } else {
            info!("File: {}", path.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn listing_a_folder_goes_through_its_subfolders_and_fails_without_it() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("subdir")).unwrap();
        fs::write(dir.path().join("subdir").join("file.txt"), "content").unwrap();

        assert!(list_files(dir.path()).is_ok());
        assert!(list_files(&dir.path().join("missing")).is_err());
    }
}
