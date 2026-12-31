// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The two archives of a tally: its folder as it is, and the same folder
//! with names people can read and with the files that a report protects with
//! a password encrypted.

use super::document_uploads::{upload_document, DocumentSink, DocumentUpload};
use super::encrypter::{encrypted_file_path, TallyFileEncryption};
use super::renamer::FolderRenamer;
use crate::services::compress::{create_archive_from_folder, ArchiveBuilder, ArchiveEntry};
use crate::services::file_content::FileContent;
use anyhow::{anyhow, Context, Result};
use sequent_core::election_config::manifest::{
    sha256_hex, FileEntry, ReportManifest, REPORT_MANIFEST_NAME,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempPath;
use velvet::pipes::report_manifest::{read_folder_manifest, SealedManifests};

pub const TALLY_ARCHIVE_NAME: &str = "tally.tar.gz";
pub const TALLY_ARCHIVE_MEDIA_TYPE: &str = "application/gzip";

/// Where velvet writes the output of each of its pipes, below the tally's
/// folder.
const OUTPUTS_FOLDER: &str = "output";

/// What a tally's archives are built from, and where they are uploaded.
pub struct TallyArchivesJob {
    /// The tally's folder, its hash manifests already sealed. It is only
    /// read, and must not change until the job ends.
    pub folder: PathBuf,
    /// What the ids in the folders' names are replaced with.
    pub names: HashMap<String, String>,
    pub file_encryption: TallyFileEncryption,
    /// The password that both archives are encrypted with, if any.
    pub password: Option<Arc<str>>,
    pub original_key: String,
    pub renamed_key: String,
}

/// A tally's archives, once uploaded. Their sizes are those before they are
/// encrypted.
#[derive(Debug)]
pub struct UploadedTallyArchives {
    pub original_size: u64,
    pub renamed_size: u64,
    /// The hash manifests that the renamed archive holds of each output.
    pub renamed_manifests: Vec<SealedManifests>,
}

/// Builds and uploads the archives one after the other: each is removed from
/// disk once uploaded.
pub async fn build_and_upload_tally_archives(
    job: TallyArchivesJob,
    sink: Arc<dyn DocumentSink>,
) -> Result<UploadedTallyArchives> {
    let TallyArchivesJob {
        folder,
        names,
        file_encryption,
        password,
        original_key,
        renamed_key,
    } = job;

    let source = folder.clone();
    let original = tokio::task::spawn_blocking(move || {
        create_archive_from_folder(&source, /* compress */ true)
    })
    .await??;
    let original_size =
        upload_tally_archive(original, original_key, password.clone(), sink.as_ref())
            .await
            .context("Error uploading the tally archive")?;

    let renamed = tokio::task::spawn_blocking(move || {
        create_renamed_archive(&folder, &names, &file_encryption)
    })
    .await??;
    let renamed_size = upload_tally_archive(renamed.archive, renamed_key, password, sink.as_ref())
        .await
        .context("Error uploading the renamed tally archive")?;

    Ok(UploadedTallyArchives {
        original_size,
        renamed_size,
        renamed_manifests: renamed.manifests,
    })
}

async fn upload_tally_archive(
    (_temporary, path, size): (TempPath, String, u64),
    key: String,
    password: Option<Arc<str>>,
    sink: &dyn DocumentSink,
) -> Result<u64> {
    let upload = DocumentUpload::new(
        key,
        TALLY_ARCHIVE_NAME,
        TALLY_ARCHIVE_MEDIA_TYPE,
        &path,
        password,
    )?;
    upload_document(sink, upload).await?;
    Ok(size)
}

struct RenamedArchive {
    archive: (TempPath, String, u64),
    manifests: Vec<SealedManifests>,
}

/// Archives the tally's folder with the ids in its folders' names replaced,
/// and an encrypted copy of each file that has a password. The hash manifests
/// in the archive are those that sealing its content would write.
fn create_renamed_archive(
    folder: &Path,
    names: &HashMap<String, String>,
    file_encryption: &TallyFileEncryption,
) -> Result<RenamedArchive> {
    let renamer = FolderRenamer::new(names);
    let mut archive = ArchiveBuilder::new()?;
    // Archived after everything they may list: first those of the reports'
    // folders, then each output's, which lists its folders' ones.
    let mut folder_manifests: Vec<PathBuf> = vec![];
    let mut output_manifests: Vec<PathBuf> = vec![];
    let mut encrypted_files: HashMap<PathBuf, HashMap<String, FileEntry>> = HashMap::new();
    archive.append_folder(folder, |path, is_dir| {
        let renamed = renamer.rename_relative_path(path, is_dir);
        if is_dir {
            return Ok(ArchiveEntry::Unchanged(renamed));
        }
        let (parent, name) = parent_and_name(path)?;
        if name == REPORT_MANIFEST_NAME {
            if parent.parent() == Some(Path::new(OUTPUTS_FOLDER)) {
                output_manifests.push(parent.to_path_buf());
            } else {
                folder_manifests.push(parent.to_path_buf());
            }
            return Ok(ArchiveEntry::LeftOut);
        }
        let Some(password) = file_encryption.password_for(path)? else {
            return Ok(ArchiveEntry::Unchanged(renamed));
        };
        let content = FileContent::read(&folder.join(path), Some(password))?;
        let entry = file_entry(encrypted_file_path(&name), &content)?;
        encrypted_files
            .entry(parent.to_path_buf())
            .or_default()
            .insert(name, entry);
        let renamed = encrypted_file_path(&renamed.to_string_lossy());
        Ok(ArchiveEntry::Replaced(PathBuf::from(renamed), content))
    })?;

    let mut append_manifest = |parent: &Path, content: &FileContent| {
        let path = parent.join(REPORT_MANIFEST_NAME);
        archive.append_content(
            &renamer.rename_relative_path(&path, false),
            content,
            &folder.join(&path),
        )
    };
    let mut changed_manifests: HashMap<PathBuf, FileEntry> = HashMap::new();
    for parent in folder_manifests {
        let content = match encrypted_files.remove(&parent) {
            Some(mut encrypted) => {
                let manifest = manifest_with(&folder.join(&parent), |file| {
                    encrypted.remove(&file.path).unwrap_or(file)
                })?;
                let content = FileContent::InMemory(manifest.to_bytes()?);
                let path = parent.join(REPORT_MANIFEST_NAME);
                changed_manifests.insert(path, file_entry(String::new(), &content)?);
                content
            }
            None => FileContent::read(&folder.join(&parent).join(REPORT_MANIFEST_NAME), None)?,
        };
        append_manifest(&parent, &content)?;
    }
    output_manifests.sort();
    let mut manifests = vec![];
    for output in output_manifests {
        let manifest = manifest_with(&folder.join(&output), |file| {
            let renamed = renamer.rename_relative_path(Path::new(&file.path), false);
            FileEntry {
                path: renamed.to_string_lossy().to_string(),
                ..changed_manifests
                    .remove(&output.join(&file.path))
                    .unwrap_or(file)
            }
        })?;
        let bytes = manifest.to_bytes()?;
        manifests.push(SealedManifests {
            manifest,
            sha256: sha256_hex(&bytes),
        });
        append_manifest(&output, &FileContent::InMemory(bytes))?;
    }

    Ok(RenamedArchive {
        archive: archive.finish()?,
        manifests,
    })
}

fn parent_and_name(path: &Path) -> Result<(&Path, String)> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok((parent, name.to_string_lossy().to_string())),
        _ => Err(anyhow!("{} is not a file's path", path.display())),
    }
}

/// What a hash manifest lists of a file.
fn file_entry(path: String, content: &FileContent) -> Result<FileEntry> {
    Ok(FileEntry {
        path,
        size: content.size()?,
        sha256: content.sha256()?,
        members: vec![],
    })
}

/// The hash manifest that `folder` holds, with each file as `entry` gives it.
fn manifest_with(
    folder: &Path,
    entry: impl FnMut(FileEntry) -> FileEntry,
) -> Result<ReportManifest> {
    let mut manifest = read_folder_manifest(folder)
        .map_err(|error| anyhow!("{error}"))?
        .with_context(|| format!("{} has no hash manifest", folder.display()))?;
    manifest.files = manifest.files.into_iter().map(entry).collect();
    manifest
        .files
        .sort_by(|left, right| left.path.cmp(&right.path));
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::super::document_uploads::tests::{decrypted, RecordingSink};
    use super::*;
    use crate::postgres::reports::ReportType;
    use crate::services::reports::generation::seal_tally_outputs;
    use flate2::read::GzDecoder;
    use sequent_core::election_config::manifest::ConfigurationStamp;
    use std::collections::BTreeMap;
    use std::fs;
    use velvet::pipes::report_manifest::write_folder_manifest;
    use walkdir::WalkDir;

    const ELECTION: &str = "00000001-0000-4000-8000-000000000001";
    const OTHER_ELECTION: &str = "00000001-0000-4000-8000-000000000002";
    const CONTEST: &str = "00000002-0000-4000-8000-000000000001";
    const AREA: &str = "00000003-0000-4000-8000-000000000001";
    const PASSWORD: &str = "a password";

    /// The files of a small tally, by their path in its folder.
    fn tally_files() -> Vec<String> {
        let mut files = vec!["velvet-config.json".to_string()];
        for election in [ELECTION, OTHER_ELECTION] {
            for folder in [
                format!("election__{election}"),
                format!("election__{election}/all_areas"),
                format!("election__{election}/area__{AREA}"),
                format!("election__{election}/contest__{CONTEST}/area__{AREA}"),
            ] {
                for file in ["report.html", "report.json"] {
                    files.push(format!("output/velvet-generate-reports/{folder}/{file}"));
                }
            }
            for file in ["ballot_images.html", "ballot_images.pdf"] {
                files.push(format!(
                    "output/velvet-ballot-images/election__{election}/contest__{CONTEST}/area__{AREA}/{file}"
                ));
            }
        }
        files
    }

    fn stamp() -> ConfigurationStamp {
        ConfigurationStamp {
            external_id: "event".to_string(),
            revision: 2,
            manifest_sha256: "ab".repeat(32),
            template_sha256: "cd".repeat(32),
        }
    }

    /// A tally's folder, each of its files with its own path as content.
    fn tally_folder() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for file in tally_files() {
            let path = root.path().join(&file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        fs::create_dir_all(root.path().join("output/velvet-empty")).unwrap();
        root
    }

    /// The same for an event imported from a signed configuration: its
    /// reports have hash manifests.
    fn sealed_tally_folder() -> (tempfile::TempDir, Vec<SealedManifests>) {
        let root = tally_folder();
        for (output, report_type) in [
            ("velvet-generate-reports", "ELECTORAL_RESULTS"),
            ("velvet-ballot-images", "BALLOT_IMAGES"),
        ] {
            for entry in WalkDir::new(root.path().join("output").join(output)) {
                let entry = entry.unwrap();
                let holds_files = entry.file_type().is_dir()
                    && fs::read_dir(entry.path())
                        .unwrap()
                        .any(|child| child.unwrap().path().is_file());
                if holds_files {
                    write_folder_manifest(entry.path(), report_type, &stamp()).unwrap();
                }
            }
        }
        let sealed = seal_tally_outputs(root.path()).unwrap();
        assert_eq!(sealed.len(), 2);
        (root, sealed)
    }

    fn names() -> HashMap<String, String> {
        HashMap::from([
            (
                ELECTION.to_string(),
                format!("Élection Générale__{ELECTION}"),
            ),
            (CONTEST.to_string(), format!("Mayor (Round 1)__{CONTEST}")),
            (AREA.to_string(), format!("North__{AREA}")),
        ])
    }

    /// The path in the renamed archive of a file of the folder.
    fn renamed(path: &str) -> String {
        path.replace(ELECTION, &format!("Élection_Générale__{ELECTION}"))
            .replace(CONTEST, &format!("Mayor__Round_1___{CONTEST}"))
            .replace(AREA, &format!("North__{AREA}"))
    }

    /// The ballot images of one of the two elections have a password.
    fn file_encryption() -> TallyFileEncryption {
        TallyFileEncryption {
            passwords: HashMap::from([(
                (ReportType::BALLOT_IMAGES.to_string(), ELECTION.to_string()),
                Some(PASSWORD.to_string()),
            )]),
        }
    }

    fn is_encrypted(path: &str) -> bool {
        path.contains("ballot_images") && path.contains(ELECTION)
    }

    /// The files below a folder, with their content.
    fn files_of(folder: &Path) -> BTreeMap<String, Vec<u8>> {
        WalkDir::new(folder)
            .into_iter()
            .map(Result::unwrap)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                let path = entry.path().strip_prefix(folder).unwrap();
                (path.display().to_string(), fs::read(entry.path()).unwrap())
            })
            .collect()
    }

    fn extracted(archive: &[u8]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        tar::Archive::new(GzDecoder::new(archive))
            .unpack(folder.path())
            .unwrap();
        folder
    }

    fn is_manifest(path: &str) -> bool {
        path.ends_with(REPORT_MANIFEST_NAME)
    }

    fn check_renamed_files(archived: &BTreeMap<String, Vec<u8>>) {
        let mut expected: Vec<String> = tally_files()
            .iter()
            .map(|path| match is_encrypted(path) {
                true => format!("{}.enc", renamed(path)),
                false => renamed(path),
            })
            .collect();
        expected.sort();
        let paths: Vec<&String> = archived.keys().filter(|path| !is_manifest(path)).collect();
        assert_eq!(paths, expected.iter().collect::<Vec<_>>());
        assert_eq!(
            paths.iter().filter(|path| path.ends_with(".enc")).count(),
            2
        );
        for path in tally_files() {
            if is_encrypted(&path) {
                let encrypted = &archived[&format!("{}.enc", renamed(&path))];
                assert_ne!(encrypted, path.as_bytes());
                assert_eq!(decrypted(encrypted, PASSWORD), path.as_bytes());
            } else {
                assert_eq!(archived[&renamed(&path)], path.as_bytes());
            }
        }
    }

    #[test]
    fn a_renamed_archive_has_every_file_and_folder_under_its_new_name() {
        let folder = tally_folder();
        let before = files_of(folder.path());
        let renamed = create_renamed_archive(folder.path(), &names(), &file_encryption()).unwrap();
        assert!(renamed.manifests.is_empty());
        let (path, _, _) = renamed.archive;
        let extracted = extracted(&fs::read(&path).unwrap());
        let archived = files_of(extracted.path());
        assert_eq!(archived.len(), tally_files().len());
        check_renamed_files(&archived);
        assert!(extracted.path().join("output/velvet-empty").is_dir());
        assert_eq!(files_of(folder.path()), before);
    }

    /// Sealing what was extracted changes nothing and gives the same hash
    /// manifests: they list the archive's own files.
    #[test]
    fn the_manifests_of_a_renamed_archive_are_those_of_its_content() {
        let (folder, original) = sealed_tally_folder();
        let before = files_of(folder.path());
        for file_encryption in [TallyFileEncryption::default(), file_encryption()] {
            let renamed =
                create_renamed_archive(folder.path(), &names(), &file_encryption).unwrap();
            let (path, _, _) = renamed.archive;
            let extracted = extracted(&fs::read(&path).unwrap());
            let archived = files_of(extracted.path());
            assert_eq!(archived.len(), before.len());
            assert_eq!(
                seal_tally_outputs(extracted.path()).unwrap(),
                renamed.manifests
            );
            assert_eq!(files_of(extracted.path()), archived);
            assert_eq!(renamed.manifests.len(), original.len());
            for (renamed, original) in renamed.manifests.iter().zip(&original) {
                assert_eq!(renamed.manifest.report_type, original.manifest.report_type);
                assert_ne!(renamed.sha256, original.sha256);
            }
        }
        let renamed = create_renamed_archive(folder.path(), &names(), &file_encryption()).unwrap();
        let extracted = extracted(&fs::read(&renamed.archive.0).unwrap());
        check_renamed_files(&files_of(extracted.path()));
        assert_eq!(files_of(folder.path()), before);
    }

    #[test]
    fn a_file_whose_password_is_missing_fails_the_renamed_archive() {
        let folder = tally_folder();
        let mut file_encryption = file_encryption();
        for password in file_encryption.passwords.values_mut() {
            *password = None;
        }
        let error = create_renamed_archive(folder.path(), &names(), &file_encryption)
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "Encryption password not found");
    }

    #[test]
    fn a_manifest_that_cannot_be_read_fails_the_renamed_archive() {
        let (folder, _) = sealed_tally_folder();
        let manifest = folder.path().join(format!(
            "output/velvet-ballot-images/election__{ELECTION}/contest__{CONTEST}/area__{AREA}/{REPORT_MANIFEST_NAME}"
        ));
        fs::write(&manifest, "not a manifest").unwrap();
        let error = create_renamed_archive(folder.path(), &names(), &file_encryption())
            .err()
            .unwrap();
        assert!(
            error.to_string().contains(REPORT_MANIFEST_NAME),
            "{error:#}"
        );

        assert!(manifest_with(folder.path(), |file| file).is_err());
        assert!(parent_and_name(Path::new("/")).is_err());
    }

    fn job(folder: &Path, password: Option<&str>) -> TallyArchivesJob {
        TallyArchivesJob {
            folder: folder.to_path_buf(),
            names: names(),
            file_encryption: file_encryption(),
            password: password.map(Arc::from),
            original_key: "original".to_string(),
            renamed_key: "renamed".to_string(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn both_archives_are_uploaded_and_encrypted_when_there_is_a_password() {
        let (folder, _) = sealed_tally_folder();
        let before = files_of(folder.path());
        for password in [None, Some(PASSWORD)] {
            let sink = Arc::new(RecordingSink::default());
            let uploaded =
                build_and_upload_tally_archives(job(folder.path(), password), sink.clone())
                    .await
                    .unwrap();
            let received = sink.received.lock().unwrap().clone();
            let keys: Vec<&str> = received.iter().map(|upload| upload.key.as_str()).collect();
            assert_eq!(keys, ["original", "renamed"]);
            let archives: Vec<Vec<u8>> = received
                .iter()
                .map(|upload| {
                    assert_eq!(upload.name, "tally.tar.gz");
                    assert_eq!(upload.media_type, "application/gzip");
                    match password {
                        Some(password) => decrypted(&upload.body, password),
                        None => upload.body.clone(),
                    }
                })
                .collect();
            assert_eq!(uploaded.original_size, archives[0].len() as u64);
            assert_eq!(uploaded.renamed_size, archives[1].len() as u64);
            assert_eq!(files_of(extracted(&archives[0]).path()), before);
            let renamed = extracted(&archives[1]);
            check_renamed_files(&files_of(renamed.path()));
            assert_eq!(
                seal_tally_outputs(renamed.path()).unwrap(),
                uploaded.renamed_manifests
            );
        }
        assert_eq!(files_of(folder.path()), before);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_upload_fails_the_archives() {
        let folder = tally_folder();
        for (key, context) in [
            ("original", "Error uploading the tally archive"),
            ("renamed", "Error uploading the renamed tally archive"),
        ] {
            let sink = Arc::new(RecordingSink::refusing(key));
            let error = build_and_upload_tally_archives(job(folder.path(), None), sink.clone())
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), context);
            assert_eq!(error.root_cause().to_string(), "upload refused");
            let uploaded = usize::from(key == "renamed");
            assert_eq!(sink.received.lock().unwrap().len(), uploaded);
        }
    }

    #[tokio::test]
    async fn a_missing_folder_fails_the_archives() {
        let folder = tally_folder().path().to_path_buf();
        let sink = Arc::new(RecordingSink::default());
        assert!(build_and_upload_tally_archives(job(&folder, None), sink)
            .await
            .is_err());
    }
}
