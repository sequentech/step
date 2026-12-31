// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Context, Result};
use std::fs;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use tracing::{info, instrument};
use walkdir::WalkDir;
use zip::read::ZipArchive;
use zip::write::{FileOptions, SimpleFileOptions};

#[instrument(skip_all, err)]
pub fn compress_folder_to_zip(src_dir: &Path, dst_file: &Path) -> Result<()> {
    let path = src_dir.clone();
    let file = File::create(dst_file)
        .with_context(|| format!("Failed to create destination file: {:?}", dst_file))?;
    let mut zip = zip::ZipWriter::new(file);

    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o755);

    for entry in WalkDir::new(path) {
        let entry = entry.with_context(|| format!("Failed to access entry in path: {:?}", path))?;
        let entry_path = entry.path();
        let name = entry_path
            .strip_prefix(Path::new(path))
            .with_context(|| format!("Failed to strip prefix from path: {:?}", entry_path))?;

        info!("Adding entry to zip :{}", name.display());

        if entry_path.is_file() {
            zip.start_file_from_path(name, options)
                .with_context(|| format!("Failed to add file to zip: {:?}", entry_path))?;
            let mut f = File::open(entry_path)
                .with_context(|| format!("Failed to open file: {:?}", entry_path))?;
            io::copy(&mut f, &mut zip)
                .with_context(|| format!("Failed to write file to zip: {:?}", entry_path))?;
        } else if name.as_os_str().len() != 0 {
            zip.add_directory_from_path(name, options)
                .with_context(|| format!("Failed to add directory to zip: {:?}", entry_path))?;
        }
    }
    zip.finish()
        .with_context(|| "Failed to finish writing zip file")?;
    Ok(())
}

#[instrument(skip_all, err)]
pub fn unzip_file(src_file: &Path, dst_dir: &Path) -> Result<()> {
    let file = File::open(src_file)
        .with_context(|| format!("Failed to open source zip file: {:?}", src_file))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("Failed to read zip archive: {:?}", src_file))?;

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .with_context(|| format!("Failed to access file in archive at index: {}", i))?;
        let mangled_name = file
            .mangled_name()
            .context("Invalid file name in archive")?;
        let out_path = dst_dir.join(mangled_name);

        if file.is_dir() {
            fs::create_dir_all(&out_path)
                .with_context(|| format!("Failed to create directory: {:?}", out_path))?;
        } else {
            if let Some(p) = out_path.parent() {
                if !p.exists() {
                    fs::create_dir_all(p)
                        .with_context(|| format!("Failed to create directory: {:?}", p))?;
                }
            }
            let mut outfile = File::create(&out_path)
                .with_context(|| format!("Failed to create output file: {:?}", out_path))?;
            io::copy(&mut file, &mut outfile)
                .with_context(|| format!("Failed to write file: {:?}", out_path))?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            if let Some(mode) = file.unix_mode() {
                fs::set_permissions(&out_path, fs::Permissions::from_mode(mode))
                    .with_context(|| format!("Failed to set permissions for: {:?}", out_path))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn compress_then_unzip_round_trips_files_and_directories() {
        let src = tempdir().unwrap();
        fs::create_dir_all(src.path().join("nested/empty")).unwrap();
        fs::write(src.path().join("top.txt"), b"top level").unwrap();
        fs::write(src.path().join("nested/inner.txt"), b"inner file").unwrap();

        let work = tempdir().unwrap();
        let archive = work.path().join("out.zip");
        compress_folder_to_zip(src.path(), &archive).unwrap();

        let dst = work.path().join("extracted");
        fs::create_dir_all(&dst).unwrap();
        unzip_file(&archive, &dst).unwrap();

        assert_eq!(fs::read(dst.join("top.txt")).unwrap(), b"top level");
        assert_eq!(
            fs::read(dst.join("nested/inner.txt")).unwrap(),
            b"inner file"
        );
        assert!(dst.join("nested/empty").is_dir());
    }

    #[test]
    fn unzip_keeps_entries_inside_the_destination() {
        let work = tempdir().unwrap();
        let archive = work.path().join("traversal.zip");
        let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
        writer
            .start_file("../escaped.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"contained").unwrap();
        writer.finish().unwrap();

        let dst = work.path().join("extracted");
        fs::create_dir_all(&dst).unwrap();
        unzip_file(&archive, &dst).unwrap();

        assert!(!work.path().join("escaped.txt").exists());
        assert_eq!(fs::read(dst.join("escaped.txt")).unwrap(), b"contained");
    }
}
