// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::consolidation::aes_256_cbc_encrypt::encrypt_file_aes_256_cbc;
use crate::types::error::Result;
use anyhow::Context;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use sequent_core::util::temp_path::generate_temp_file;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Component;
use std::path::{Path, PathBuf};
use tempfile::{tempdir_in, TempDir, TempPath};
use tracing::{event, instrument, Level};

/// Generates a .tar or .tar.gz file from a folder, returning its path, string representation, and file size.
///
/// # Arguments
/// * `folder_path` - The path to the folder to be archived.
/// * `compress` - If true, creates a compressed .tar.gz file; otherwise, creates an uncompressed .tar file.
#[instrument(err)]
pub fn create_archive_from_folder(
    folder_path: &Path,
    compress: bool,
) -> Result<(TempPath, String, u64)> {
    let extension = if compress { ".tar.gz" } else { ".tar" };
    let tar_temp_file = generate_temp_file("tally-", extension)
        .with_context(|| format!("Error generating temporary {} file", extension))?;

    // Reopen the temp file for writing. This handle will be used by the archiver/compressor.
    let file_write_handle = tar_temp_file
        .reopen()
        .with_context(|| "Couldn't reopen temporary file for writing")?;

    // Get the TempPath, which ensures the file is deleted when this path goes out of scope.
    // The NamedTempFile is consumed here.
    let tar_file_temp_path = tar_temp_file.into_temp_path();
    let tar_file_str = tar_file_temp_path.to_string_lossy().to_string();

    if !folder_path.is_dir() {
        return Err(format!(
            // Using anyhow::anyhow for a simpler error creation
            "Path doesn't exist or it's not a folder: {}",
            folder_path.display()
        )
        .into());
    }

    if compress {
        let gz_encoder = GzEncoder::new(&file_write_handle, Compression::default());
        let mut tar_builder = tar::Builder::new(gz_encoder);
        tar_builder.append_dir_all("", folder_path)?;
        // Must finish the GzEncoder to finalize the GZip stream and get the underlying writer.
        let finished_gz_encoder = tar_builder.into_inner()?;
        finished_gz_encoder.finish()?;
    } else {
        let mut tar_builder = tar::Builder::new(&file_write_handle);
        tar_builder.append_dir_all("", folder_path)?;
        // Must finish the TarBuilder to finalize the TAR archive (write trailing null blocks).
        tar_builder.finish()?;
    }

    // Ensure all data is flushed from OS buffers to the disk.
    file_write_handle.sync_all()?;

    let file_size = file_write_handle
        .metadata()
        .with_context(|| "Failed to get metadata from temporary archive file")?
        .len();
    event!(
        Level::INFO,
        "Archive file ({}) size: {} bytes",
        extension,
        file_size
    );

    Ok((tar_file_temp_path, tar_file_str, file_size))
}

/// How one entry of a folder is written by [`create_mapped_archive_from_folder`].
pub struct ArchiveEntryPlan {
    /// Path of the entry in the archive.
    pub name: PathBuf,
    /// When set, the file is stored encrypted with this password.
    pub encryption_password: Option<String>,
}

/// Like [`create_archive_from_folder`], with each entry's archive path (and
/// optional encryption) chosen by `plan`, which receives the path relative to
/// `folder_path` and whether it is a directory. The folder is read once and
/// left untouched: nothing is copied or renamed on disk. Entries are written
/// in the same order as [`tar::Builder::append_dir_all`] does.
#[instrument(err, skip(plan))]
pub fn create_mapped_archive_from_folder<F>(
    folder_path: &Path,
    compress: bool,
    mut plan: F,
) -> Result<(TempPath, String, u64)>
where
    F: FnMut(&Path, bool) -> anyhow::Result<ArchiveEntryPlan>,
{
    if !folder_path.is_dir() {
        return Err(format!(
            "Path doesn't exist or it's not a folder: {}",
            folder_path.display()
        )
        .into());
    }
    let extension = if compress { ".tar.gz" } else { ".tar" };
    let tar_temp_file = generate_temp_file("tally-", extension)
        .with_context(|| format!("Error generating temporary {} file", extension))?;
    let file_write_handle = tar_temp_file
        .reopen()
        .with_context(|| "Couldn't reopen temporary file for writing")?;
    let tar_file_temp_path = tar_temp_file.into_temp_path();
    let tar_file_str = tar_file_temp_path.to_string_lossy().to_string();
    let encrypted_dir =
        tempfile::tempdir().with_context(|| "Error creating a directory for encrypted files")?;

    let writer = BufWriter::new(&file_write_handle);
    if compress {
        let mut tar_builder = tar::Builder::new(GzEncoder::new(writer, Compression::fast()));
        append_mapped_folder(
            &mut tar_builder,
            folder_path,
            encrypted_dir.path(),
            &mut plan,
        )?;
        tar_builder
            .into_inner()?
            .finish()?
            .into_inner()
            .map_err(|err| err.into_error())?;
    } else {
        let mut tar_builder = tar::Builder::new(writer);
        append_mapped_folder(
            &mut tar_builder,
            folder_path,
            encrypted_dir.path(),
            &mut plan,
        )?;
        tar_builder
            .into_inner()?
            .into_inner()
            .map_err(|err| err.into_error())?;
    }
    file_write_handle.sync_all()?;

    let file_size = file_write_handle
        .metadata()
        .with_context(|| "Failed to get metadata from temporary archive file")?
        .len();
    event!(
        Level::INFO,
        "Archive file ({}) size: {} bytes",
        extension,
        file_size
    );

    Ok((tar_file_temp_path, tar_file_str, file_size))
}

fn append_mapped_folder<W, F>(
    tar_builder: &mut tar::Builder<W>,
    folder_path: &Path,
    encrypted_dir: &Path,
    plan: &mut F,
) -> anyhow::Result<()>
where
    W: Write,
    F: FnMut(&Path, bool) -> anyhow::Result<ArchiveEntryPlan>,
{
    // Same traversal as tar's append_dir_all (which follows symlinks), so
    // the entries come in the same order as in an archive of the folder.
    let mut stack = vec![(folder_path.to_path_buf(), true)];
    while let Some((source, is_dir)) = stack.pop() {
        let relative = source.strip_prefix(folder_path)?;
        if is_dir || source.is_dir() {
            for entry in fs::read_dir(&source)? {
                let entry = entry?;
                stack.push((entry.path(), entry.file_type()?.is_dir()));
            }
            if relative != Path::new("") {
                let entry_plan = plan(relative, true)?;
                tar_builder.append_dir(&entry_plan.name, &source)?;
            }
            continue;
        }
        let entry_plan = plan(relative, false)?;
        match entry_plan.encryption_password {
            None => tar_builder.append_path_with_name(&source, &entry_plan.name)?,
            Some(password) => {
                let encrypted = encrypted_dir.join("encrypted");
                encrypt_file_aes_256_cbc(
                    &source.to_string_lossy(),
                    &encrypted.to_string_lossy(),
                    &password,
                )?;
                tar_builder.append_path_with_name(&encrypted, &entry_plan.name)?;
                fs::remove_file(&encrypted)?;
            }
        }
    }
    Ok(())
}

/// Decompresses/extracts a .tar.gz or .tar file into a temporary directory, returning the directory path.
///
/// # Arguments
/// * `file_path` - The path to the .tar.gz or .tar file to be decompressed/extracted.
/// * `is_compressed` - If true, assumes the file is a .tar.gz and decompresses it;
///                    otherwise, assumes it's a .tar file and extracts it directly.
#[instrument(err)]
pub fn extract_archive_to_temp_dir(file_path: &Path, is_compressed: bool) -> Result<TempDir> {
    extract_archive_to_temp_dir_in(file_path, is_compressed, &std::env::temp_dir())
}

/// Like [`extract_archive_to_temp_dir`], creating the directory inside
/// `parent`. The directory is removed when the returned [`TempDir`] is
/// dropped, and also when extraction fails part-way.
pub fn extract_archive_to_temp_dir_in(
    file_path: &Path,
    is_compressed: bool,
    parent: &Path,
) -> Result<TempDir> {
    let temp_dir = tempdir_in(parent)
        .with_context(|| "Error generating temporary directory for extraction")?;
    let temp_dir_path_buf = temp_dir.path().to_path_buf();

    let file_to_read = File::open(file_path)
        .with_context(|| format!("Couldn't open archive file: {}", file_path.display()))?;

    if is_compressed {
        let gz_decoder = GzDecoder::new(file_to_read); // GzDecoder takes ownership of file_to_read
        let mut archive = tar::Archive::new(gz_decoder); // Archive takes ownership of gz_decoder
        archive
            .unpack(&temp_dir_path_buf)
            .with_context(|| "Error unpacking the compressed tar.gz archive")?;
        event!(
            Level::INFO,
            "Decompressed .tar.gz into directory: {}",
            temp_dir_path_buf.display()
        );
    } else {
        let mut archive = tar::Archive::new(file_to_read); // Archive takes ownership of file_to_read
        archive
            .unpack(&temp_dir_path_buf)
            .with_context(|| "Error unpacking the .tar archive")?;
        event!(
            Level::INFO,
            "Extracted .tar into directory: {}",
            temp_dir_path_buf.display()
        );
    }

    Ok(temp_dir)
}

/// Extracts only the entries of an uncompressed `.tar` file whose path is
/// `entry_path` (ignoring `./` components) into a new temporary directory, at
/// the same relative path a full extraction would give them. A tally archive
/// is several gigabytes; this reads it once without writing the rest to disk.
/// If the archive holds the entry more than once, the last one wins, as with
/// a full extraction. It is an error if the entry is missing.
#[instrument(err)]
pub fn extract_tar_entry_to_temp_dir(file_path: &Path, entry_path: &Path) -> Result<TempDir> {
    extract_tar_entry_to_temp_dir_in(file_path, entry_path, &std::env::temp_dir())
}

pub fn extract_tar_entry_to_temp_dir_in(
    file_path: &Path,
    entry_path: &Path,
    parent: &Path,
) -> Result<TempDir> {
    fn normalized(path: &Path) -> std::path::PathBuf {
        path.components()
            .filter(|component| !matches!(component, Component::CurDir))
            .collect()
    }

    let wanted = normalized(entry_path);
    let temp_dir = tempdir_in(parent)
        .with_context(|| "Error generating temporary directory for extraction")?;
    let file_to_read = File::open(file_path)
        .with_context(|| format!("Couldn't open archive file: {}", file_path.display()))?;
    let mut archive = tar::Archive::new(file_to_read);

    let mut found = false;
    for entry in archive
        .entries()
        .with_context(|| "Error reading the .tar archive")?
    {
        let mut entry = entry.with_context(|| "Error reading the .tar archive")?;
        let path = entry
            .path()
            .with_context(|| "Error reading a .tar entry path")?
            .into_owned();
        if normalized(&path) == wanted {
            entry
                .unpack_in(temp_dir.path())
                .with_context(|| format!("Error unpacking {}", path.display()))?;
            found = true;
        }
    }

    if !found {
        return Err(format!(
            "Entry {} not found in archive {}",
            entry_path.display(),
            file_path.display()
        )
        .into());
    }
    event!(
        Level::INFO,
        "Extracted {} from .tar into directory: {}",
        entry_path.display(),
        temp_dir.path().display()
    );

    Ok(temp_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample_folder() -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("velvet-config.json"), b"{\"a\": 1}").unwrap();
        fs::create_dir_all(folder.path().join("output/election__1")).unwrap();
        fs::write(
            folder.path().join("output/election__1/report.html"),
            b"<p>1</p>",
        )
        .unwrap();
        folder
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut found: Vec<String> = walkdir::WalkDir::new(dir)
            .min_depth(1)
            .into_iter()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().strip_prefix(dir).unwrap().display().to_string())
            .collect();
        found.sort();
        found
    }

    #[test]
    fn extracting_one_entry_writes_only_that_entry_with_the_same_content() {
        let folder = sample_folder();
        let (tar_path, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
        let parent = tempfile::tempdir().unwrap();

        let full = extract_archive_to_temp_dir_in(&tar_path, false, parent.path()).unwrap();
        let one = extract_tar_entry_to_temp_dir_in(
            &tar_path,
            Path::new("velvet-config.json"),
            parent.path(),
        )
        .unwrap();

        assert_eq!(entries(one.path()), vec!["velvet-config.json".to_string()]);
        assert_eq!(
            fs::read(one.path().join("velvet-config.json")).unwrap(),
            fs::read(full.path().join("velvet-config.json")).unwrap()
        );
    }

    #[test]
    fn a_missing_entry_is_an_error_and_leaves_no_temp_dir() {
        let folder = sample_folder();
        let (tar_path, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
        let parent = tempfile::tempdir().unwrap();

        let result =
            extract_tar_entry_to_temp_dir_in(&tar_path, Path::new("missing.json"), parent.path());

        assert!(result.is_err());
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_extraction_leaves_no_temp_dir() {
        let parent = tempfile::tempdir().unwrap();
        let corrupt = parent.path().join("corrupt.tar");
        fs::write(&corrupt, vec![0x42u8; 4096]).unwrap();
        let work = tempfile::tempdir().unwrap();

        assert!(extract_archive_to_temp_dir_in(&corrupt, false, work.path()).is_err());
        assert!(extract_archive_to_temp_dir_in(&corrupt, true, work.path()).is_err());
        assert!(extract_tar_entry_to_temp_dir_in(&corrupt, Path::new("a"), work.path()).is_err());
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
    }
}
