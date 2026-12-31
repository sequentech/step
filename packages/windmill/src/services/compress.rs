// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::file_content::FileContent;
use crate::types::error::Result;
use anyhow::Context;
use flate2::read::GzDecoder;
use flate2::Compression;
use sequent_core::util::temp_path::generate_temp_file;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Component;
use std::path::{Path, PathBuf};
use tempfile::{tempdir_in, TempDir, TempPath};
use tracing::{event, instrument, Level};

/// Generates a .tar or .tar.gz file from a folder, returning its path, string representation, and file size.
///
/// # Arguments
/// * `folder_path` - The path to the folder to be archived.
/// * `compress` - If true, creates a gzip-compressed .tar.gz file (fastest
///   level: tally archives are large and mostly compressible text),
///   compressed on several threads by [`ParallelGzEncoder`];
///   otherwise, creates an uncompressed .tar file.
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
        let gz_encoder =
            ParallelGzEncoder::new(BufWriter::new(&file_write_handle), Compression::fast())?;
        let mut tar_builder = tar::Builder::new(gz_encoder);
        tar_builder.append_dir_all("", folder_path)?;
        // Must finish the encoder to finalize the GZip stream and get the underlying writer.
        let finished_gz_encoder = tar_builder.into_inner()?;
        finished_gz_encoder
            .finish()?
            .into_inner()
            .map_err(|err| err.into_error())?;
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

/// What an [`ArchiveBuilder`] writes for an entry of a folder.
#[derive(Debug)]
pub enum ArchiveEntry {
    /// The entry as it is, at this path of the archive.
    Unchanged(PathBuf),
    /// Other content for the file, at this path of the archive.
    Replaced(PathBuf, FileContent),
    /// Nothing.
    LeftOut,
}

/// A compressed archive that is written entry by entry, into a temporary
/// file.
pub struct ArchiveBuilder {
    tar: tar::Builder<ParallelGzEncoder<BufWriter<File>>>,
    path: TempPath,
}

impl ArchiveBuilder {
    pub fn new() -> Result<Self> {
        let file = generate_temp_file("tally-", ".tar.gz")
            .with_context(|| "Error generating temporary .tar.gz file")?;
        let writer = file
            .reopen()
            .with_context(|| "Couldn't reopen temporary file for writing")?;
        Ok(ArchiveBuilder {
            tar: tar::Builder::new(ParallelGzEncoder::new(
                BufWriter::new(writer),
                Compression::fast(),
            )?),
            path: file.into_temp_path(),
        })
    }

    /// Adds what `map` makes of each entry below `folder`, given its path
    /// relative to `folder` and whether it is a folder. `folder` is read once
    /// and left untouched. Its entries are written in the order in which
    /// [`tar::Builder::append_dir_all`] writes them.
    pub fn append_folder<F>(&mut self, folder: &Path, mut map: F) -> anyhow::Result<()>
    where
        F: FnMut(&Path, bool) -> anyhow::Result<ArchiveEntry>,
    {
        // Same traversal as append_dir_all's, which follows symlinks.
        let mut stack = vec![(folder.to_path_buf(), true)];
        while let Some((source, is_dir)) = stack.pop() {
            let relative = source.strip_prefix(folder)?;
            let is_dir = is_dir || source.is_dir();
            if is_dir {
                for entry in fs::read_dir(&source)
                    .with_context(|| format!("Error reading {}", source.display()))?
                {
                    let entry = entry?;
                    stack.push((entry.path(), entry.file_type()?.is_dir()));
                }
                if relative == Path::new("") {
                    continue;
                }
            }
            match map(relative, is_dir)? {
                ArchiveEntry::Unchanged(path) if is_dir => self.tar.append_dir(path, &source)?,
                ArchiveEntry::Unchanged(path) => self.tar.append_path_with_name(&source, path)?,
                ArchiveEntry::Replaced(path, content) => {
                    self.append_content(&path, &content, &source)?
                }
                ArchiveEntry::LeftOut => {}
            }
        }
        Ok(())
    }

    /// Adds `content` as the file at `path`, with the owner, permissions and
    /// time of the file at `source`.
    pub fn append_content(
        &mut self,
        path: &Path,
        content: &FileContent,
        source: &Path,
    ) -> anyhow::Result<()> {
        let metadata =
            fs::metadata(source).with_context(|| format!("Error reading {}", source.display()))?;
        let mut header = tar::Header::new_gnu();
        header.set_metadata(&metadata);
        header.set_size(content.size()?);
        self.tar
            .append_data(&mut header, path, content.reader()?)
            .with_context(|| format!("Error archiving {}", path.display()))
    }

    /// Ends the archive: its path, that path as a string, and its size.
    pub fn finish(self) -> Result<(TempPath, String, u64)> {
        let file = self
            .tar
            .into_inner()?
            .finish()?
            .into_inner()
            .map_err(|err| err.into_error())?;
        file.sync_all()?;
        let size = file
            .metadata()
            .with_context(|| "Failed to get metadata from temporary archive file")?
            .len();
        event!(Level::INFO, "Archive file size: {size} bytes");
        let path = self.path.to_string_lossy().to_string();
        Ok((self.path, path, size))
    }
}

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
/// Gzip header: deflate, no flags, no mtime, fastest-level hint, unknown OS.
const GZIP_HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 4, 255];
/// Input compressed as one unit by [`ParallelGzEncoder`].
const PARALLEL_GZIP_BLOCK_SIZE: usize = 1024 * 1024;
/// Most threads one archive compresses on.
const MAX_ARCHIVE_COMPRESSION_THREADS: usize = 4;

fn archive_compression_threads() -> usize {
    std::thread::available_parallelism()
        .map(|threads| threads.get())
        .unwrap_or(1)
        .clamp(1, MAX_ARCHIVE_COMPRESSION_THREADS)
}

/// A compressed block of a [`ParallelGzEncoder`] stream.
struct DeflatedBlock {
    data: Vec<u8>,
    crc: crc32fast::Hasher,
    len: usize,
}

type BlockJob = (u64, Vec<u8>);
type BlockResult = (u64, std::io::Result<DeflatedBlock>);

/// Raw deflate of `input` ending with a sync flush: byte-aligned and not
/// final, so blocks compressed independently can be concatenated.
fn deflate_block(input: &[u8], level: Compression) -> std::io::Result<Vec<u8>> {
    let mut compress = flate2::Compress::new(level, false);
    let mut output = Vec::with_capacity(input.len() / 2 + 64);
    loop {
        if output.len() == output.capacity() {
            output.reserve(input.len() / 4 + 64);
        }
        let consumed = compress.total_in() as usize;
        compress
            .compress_vec(&input[consumed..], &mut output, flate2::FlushCompress::Sync)
            .map_err(std::io::Error::other)?;
        // The flush is complete once all input is taken and output space is
        // left over.
        if compress.total_in() as usize == input.len() && output.len() < output.capacity() {
            return Ok(output);
        }
    }
}

/// The final, empty deflate block that ends the stream.
fn deflate_end(level: Compression) -> std::io::Result<Vec<u8>> {
    let mut compress = flate2::Compress::new(level, false);
    let mut output = Vec::with_capacity(64);
    loop {
        let status = compress
            .compress_vec(&[], &mut output, flate2::FlushCompress::Finish)
            .map_err(std::io::Error::other)?;
        if status == flate2::Status::StreamEnd {
            return Ok(output);
        }
        output.reserve(64);
    }
}

/// A gzip writer that compresses its input in blocks on several threads, as
/// pigz does. Each block is deflated on its own and ends with a sync flush,
/// so the blocks join into one ordinary gzip member that any gzip reader
/// (including a single-member one such as `flate2::read::GzDecoder`) reads.
/// At most two blocks per thread are in flight at a time.
pub struct ParallelGzEncoder<W: Write> {
    inner: Option<W>,
    level: Compression,
    block_size: usize,
    buffer: Vec<u8>,
    jobs: Option<std::sync::mpsc::SyncSender<BlockJob>>,
    results: std::sync::mpsc::Receiver<BlockResult>,
    workers: Vec<std::thread::JoinHandle<()>>,
    max_in_flight: u64,
    sent: u64,
    written: u64,
    ready: std::collections::BTreeMap<u64, DeflatedBlock>,
    crc: crc32fast::Hasher,
    len: u64,
}

impl<W: Write> ParallelGzEncoder<W> {
    pub fn new(inner: W, level: Compression) -> std::io::Result<Self> {
        Self::with_block_size(
            inner,
            level,
            archive_compression_threads(),
            PARALLEL_GZIP_BLOCK_SIZE,
        )
    }

    pub fn with_block_size(
        mut inner: W,
        level: Compression,
        threads: usize,
        block_size: usize,
    ) -> std::io::Result<Self> {
        inner.write_all(&GZIP_HEADER)?;
        let threads = threads.max(1);
        let (jobs, job_receiver) = std::sync::mpsc::sync_channel::<BlockJob>(threads);
        let job_receiver = std::sync::Arc::new(std::sync::Mutex::new(job_receiver));
        let (result_sender, results) = std::sync::mpsc::channel::<BlockResult>();
        let workers = (0..threads)
            .map(|_| {
                let job_receiver = job_receiver.clone();
                let result_sender = result_sender.clone();
                std::thread::spawn(move || loop {
                    let job = match job_receiver.lock() {
                        Ok(receiver) => receiver.recv(),
                        Err(_) => return,
                    };
                    let Ok((index, input)) = job else {
                        return;
                    };
                    let block = deflate_block(&input, level).map(|data| {
                        let mut crc = crc32fast::Hasher::new();
                        crc.update(&input);
                        DeflatedBlock {
                            data,
                            crc,
                            len: input.len(),
                        }
                    });
                    if result_sender.send((index, block)).is_err() {
                        return;
                    }
                })
            })
            .collect();
        Ok(ParallelGzEncoder {
            inner: Some(inner),
            level,
            block_size: block_size.max(1),
            buffer: Vec::with_capacity(block_size.max(1)),
            jobs: Some(jobs),
            results,
            workers,
            max_in_flight: 2 * threads as u64,
            sent: 0,
            written: 0,
            ready: std::collections::BTreeMap::new(),
            crc: crc32fast::Hasher::new(),
            len: 0,
        })
    }

    fn inner_mut(&mut self) -> std::io::Result<&mut W> {
        self.inner
            .as_mut()
            .ok_or_else(|| std::io::Error::other("gzip encoder already finished"))
    }

    /// Writes the blocks that are next in order and already compressed.
    fn write_ready(&mut self) -> std::io::Result<()> {
        while let Some(block) = self.ready.remove(&self.written) {
            self.inner_mut()?.write_all(&block.data)?;
            self.crc.combine(&block.crc);
            self.len += block.len as u64;
            self.written += 1;
        }
        Ok(())
    }

    /// Waits for one compressed block and writes what is ready.
    fn receive_one(&mut self) -> std::io::Result<()> {
        let (index, block) = self
            .results
            .recv()
            .map_err(|_| std::io::Error::other("gzip compression threads stopped"))?;
        self.ready.insert(index, block?);
        self.write_ready()
    }

    fn send_buffer(&mut self) -> std::io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        while self.sent - self.written >= self.max_in_flight {
            self.receive_one()?;
        }
        let input = std::mem::replace(&mut self.buffer, Vec::with_capacity(self.block_size));
        self.jobs
            .as_ref()
            .ok_or_else(|| std::io::Error::other("gzip encoder already finished"))?
            .send((self.sent, input))
            .map_err(|_| std::io::Error::other("gzip compression threads stopped"))?;
        self.sent += 1;
        Ok(())
    }

    fn write_all_sent(&mut self) -> std::io::Result<()> {
        self.send_buffer()?;
        while self.written < self.sent {
            self.receive_one()?;
        }
        Ok(())
    }

    /// Compresses what is left, writes the gzip trailer and returns the
    /// underlying writer.
    pub fn finish(mut self) -> std::io::Result<W> {
        self.write_all_sent()?;
        let end = deflate_end(self.level)?;
        let crc = self.crc.clone().finalize();
        let len = self.len as u32;
        let mut inner = self
            .inner
            .take()
            .ok_or_else(|| std::io::Error::other("gzip encoder already finished"))?;
        inner.write_all(&end)?;
        inner.write_all(&crc.to_le_bytes())?;
        inner.write_all(&len.to_le_bytes())?;
        inner.flush()?;
        Ok(inner)
    }
}

impl<W: Write> Write for ParallelGzEncoder<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let room = self.block_size - self.buffer.len();
        let taken = room.min(data.len());
        self.buffer.extend_from_slice(&data[..taken]);
        if self.buffer.len() == self.block_size {
            self.send_buffer()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.write_all_sent()?;
        self.inner_mut()?.flush()
    }
}

impl<W: Write> Drop for ParallelGzEncoder<W> {
    fn drop(&mut self) {
        // Closing the job channel stops the threads once they are idle.
        self.jobs.take();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// Opens an archive for reading, decompressing it when it starts with the
/// gzip magic bytes. Tally archives named `.tar.gz` were stored uncompressed
/// by earlier versions, so the name cannot be trusted.
fn open_archive(file_path: &Path) -> Result<(Box<dyn Read>, bool)> {
    let file = File::open(file_path)
        .with_context(|| format!("Couldn't open archive file: {}", file_path.display()))?;
    let mut reader = BufReader::new(file);
    let is_gzip = {
        let start = reader
            .fill_buf()
            .with_context(|| format!("Couldn't read archive file: {}", file_path.display()))?;
        start.starts_with(&GZIP_MAGIC)
    };
    if is_gzip {
        Ok((Box::new(GzDecoder::new(reader)), true))
    } else {
        Ok((Box::new(reader), false))
    }
}

/// Decompresses/extracts a .tar.gz or .tar file into a temporary directory, returning the directory path.
///
/// # Arguments
/// * `file_path` - The path to the .tar.gz or .tar file to be decompressed/extracted.
/// * `is_compressed` - Ignored: whether the file is gzip-compressed is
///                    detected from its first bytes, so both archives written
///                    compressed and older ones written uncompressed are read.
#[instrument(err)]
pub fn extract_archive_to_temp_dir(file_path: &Path, is_compressed: bool) -> Result<TempDir> {
    extract_archive_to_temp_dir_in(file_path, is_compressed, &std::env::temp_dir())
}

/// Like [`extract_archive_to_temp_dir`], creating the directory inside
/// `parent`. The directory is removed when the returned [`TempDir`] is
/// dropped, and also when extraction fails part-way.
pub fn extract_archive_to_temp_dir_in(
    file_path: &Path,
    _is_compressed: bool,
    parent: &Path,
) -> Result<TempDir> {
    let temp_dir = tempdir_in(parent)
        .with_context(|| "Error generating temporary directory for extraction")?;
    let temp_dir_path_buf = temp_dir.path().to_path_buf();

    let (reader, is_gzip) = open_archive(file_path)?;
    let mut archive = tar::Archive::new(reader);
    if is_gzip {
        archive
            .unpack(&temp_dir_path_buf)
            .with_context(|| "Error unpacking the compressed tar.gz archive")?;
        event!(
            Level::INFO,
            "Decompressed .tar.gz into directory: {}",
            temp_dir_path_buf.display()
        );
    } else {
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

/// Extracts only the entries of a `.tar` or `.tar.gz` file whose path is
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
    let (reader, _) = open_archive(file_path)?;
    let mut archive = tar::Archive::new(reader);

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
        "Extracted {} from archive into directory: {}",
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

    fn read_entries(archive: &Path) -> Vec<(String, Vec<u8>)> {
        let parent = tempfile::tempdir().unwrap();
        let extracted = extract_archive_to_temp_dir_in(archive, false, parent.path()).unwrap();
        entries(extracted.path())
            .into_iter()
            .map(|name| {
                let content = fs::read(extracted.path().join(&name)).unwrap();
                (name, content)
            })
            .collect()
    }

    /// An archive of `folder` built entry by entry, each as it is.
    fn archive_built_by_entry(folder: &Path) -> (TempPath, String, u64) {
        let mut archive = ArchiveBuilder::new().unwrap();
        archive
            .append_folder(folder, |path, _| {
                Ok(ArchiveEntry::Unchanged(path.to_path_buf()))
            })
            .unwrap();
        archive.finish().unwrap()
    }

    #[test]
    fn a_compressed_archive_is_gzip_and_round_trips() {
        let folder = sample_folder();
        let (plain, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
        let (compressed, _, _) = create_archive_from_folder(folder.path(), true).unwrap();
        let (built, _, _) = archive_built_by_entry(folder.path());

        for archive in [&compressed, &built] {
            assert_eq!(fs::read(archive).unwrap()[..2], GZIP_MAGIC);
            assert_eq!(read_entries(archive), read_entries(&plain));
            for is_compressed in [false, true] {
                let parent = tempfile::tempdir().unwrap();
                let one = extract_tar_entry_to_temp_dir_in(
                    archive,
                    Path::new("output/election__1/report.html"),
                    parent.path(),
                )
                .unwrap();
                assert_eq!(
                    entries(one.path()),
                    vec!["output/election__1/report.html".to_string()]
                );
                let all =
                    extract_archive_to_temp_dir_in(archive, is_compressed, parent.path()).unwrap();
                assert_eq!(entries(all.path()).len(), 2);
            }
        }
    }

    #[test]
    fn entries_are_renamed_replaced_left_out_or_added_and_the_folder_is_untouched() {
        let folder = sample_folder();
        let before = entries(folder.path());
        let mut archive = ArchiveBuilder::new().unwrap();
        archive
            .append_folder(folder.path(), |path, is_dir| {
                assert_eq!(is_dir, folder.path().join(path).is_dir(), "{path:?}");
                Ok(match path.to_str().unwrap() {
                    "velvet-config.json" => ArchiveEntry::LeftOut,
                    "output/election__1" => ArchiveEntry::Unchanged("output/First".into()),
                    "output/election__1/report.html" => ArchiveEntry::Replaced(
                        "output/First/report.html.enc".into(),
                        FileContent::InMemory(b"other".to_vec()),
                    ),
                    _ => ArchiveEntry::Unchanged(path.to_path_buf()),
                })
            })
            .unwrap();
        archive
            .append_content(
                Path::new("added.json"),
                &FileContent::InMemory(b"{}".to_vec()),
                &folder.path().join("velvet-config.json"),
            )
            .unwrap();
        let (path, name, size) = archive.finish().unwrap();

        assert_eq!(name, path.to_string_lossy());
        assert_eq!(size, fs::metadata(&path).unwrap().len());
        assert_eq!(
            read_entries(&path),
            vec![
                ("added.json".to_string(), b"{}".to_vec()),
                (
                    "output/First/report.html.enc".to_string(),
                    b"other".to_vec()
                ),
            ]
        );
        assert_eq!(entries(folder.path()), before);
    }

    #[test]
    fn content_keeps_the_permissions_and_time_of_the_file_it_stands_for() {
        let folder = sample_folder();
        let source = folder.path().join("velvet-config.json");
        let mut archive = ArchiveBuilder::new().unwrap();
        archive
            .append_content(
                Path::new("other.json"),
                &FileContent::InMemory(b"longer than the source".to_vec()),
                &source,
            )
            .unwrap();
        let (built, _, _) = archive.finish().unwrap();
        let mut as_it_is = ArchiveBuilder::new().unwrap();
        as_it_is
            .tar
            .append_path_with_name(&source, "other.json")
            .unwrap();
        let (expected, _, _) = as_it_is.finish().unwrap();

        let header = |archive: &Path| {
            let mut archive = tar::Archive::new(GzDecoder::new(File::open(archive).unwrap()));
            let entry = archive.entries().unwrap().next().unwrap().unwrap();
            let header = entry.header();
            (
                header.mode().unwrap(),
                header.uid().unwrap(),
                header.mtime().unwrap(),
                header.entry_type(),
            )
        };
        assert_eq!(header(&built), header(&expected));
    }

    #[test]
    fn an_entry_that_cannot_be_archived_is_an_error() {
        let folder = sample_folder();
        let mut archive = ArchiveBuilder::new().unwrap();
        let refused = archive.append_folder(folder.path(), |_, _| Err(anyhow::anyhow!("refused")));
        assert_eq!(refused.unwrap_err().to_string(), "refused");

        let missing = folder.path().join("missing");
        assert!(archive
            .append_folder(&missing, |path, _| Ok(ArchiveEntry::Unchanged(
                path.to_path_buf()
            )))
            .is_err());
        assert!(archive
            .append_content(
                Path::new("other.json"),
                &FileContent::InMemory(vec![]),
                &missing
            )
            .is_err());
    }

    #[test]
    fn an_uncompressed_archive_is_still_read_whatever_the_caller_says() {
        let folder = sample_folder();
        let (plain, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
        assert_ne!(fs::read(&plain).unwrap()[..2], GZIP_MAGIC);
        let parent = tempfile::tempdir().unwrap();
        for is_compressed in [false, true] {
            let all = extract_archive_to_temp_dir_in(&plain, is_compressed, parent.path()).unwrap();
            assert_eq!(
                entries(all.path()),
                vec![
                    "output/election__1/report.html".to_string(),
                    "velvet-config.json".to_string()
                ]
            );
        }
    }

    #[test]
    fn a_corrupt_compressed_archive_leaves_no_temp_dir() {
        let folder = sample_folder();
        let (compressed, _, _) = create_archive_from_folder(folder.path(), true).unwrap();
        let bytes = fs::read(&compressed).unwrap();
        let parent = tempfile::tempdir().unwrap();
        let truncated = parent.path().join("truncated.tar.gz");
        fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
        let garbage = parent.path().join("garbage.tar.gz");
        let mut garbage_bytes = GZIP_MAGIC.to_vec();
        garbage_bytes.extend(vec![0x42u8; 4096]);
        fs::write(&garbage, garbage_bytes).unwrap();
        let empty = parent.path().join("empty.tar.gz");
        fs::write(&empty, b"").unwrap();
        let work = tempfile::tempdir().unwrap();

        for corrupt in [&truncated, &garbage] {
            assert!(extract_archive_to_temp_dir_in(corrupt, true, work.path()).is_err());
            assert!(extract_tar_entry_to_temp_dir_in(
                corrupt,
                Path::new("velvet-config.json"),
                work.path()
            )
            .is_err());
        }
        assert!(extract_tar_entry_to_temp_dir_in(
            &empty,
            Path::new("velvet-config.json"),
            work.path()
        )
        .is_err());
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
    }

    /// A tally-like folder: `files` small, compressible report files spread
    /// over area folders, about `size` bytes each.
    fn many_small_files(files: usize, size: usize) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        for index in 0..files {
            let dir = folder.path().join(format!(
                "output/velvet-generate-reports/election__e/contest__{}/area__{:08}",
                index % 7,
                index / 3
            ));
            fs::create_dir_all(&dir).unwrap();
            let mut content = String::with_capacity(size + 64);
            while content.len() < size {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                content.push_str(&format!(
                    "<tr><td>candidate {}</td><td>{}</td></tr>\n",
                    seed % 97,
                    seed % 100_000
                ));
            }
            let name = ["report.html", "report.json", "contest_result.json"][index % 3];
            fs::write(dir.join(name), content).unwrap();
        }
        folder
    }

    /// An archive of several gzip blocks, read by the tools people open the
    /// tally archives with.
    #[test]
    fn the_gzip_and_tar_commands_read_a_compressed_archive() {
        const FILES: usize = 400;
        let folder = many_small_files(FILES, 8 * 1024);
        let (_plain, _, plain_size) = create_archive_from_folder(folder.path(), false).unwrap();
        assert!(plain_size > 2 * PARALLEL_GZIP_BLOCK_SIZE as u64);
        let (compressed, _, _) = create_archive_from_folder(folder.path(), true).unwrap();

        let gzip = std::process::Command::new("gzip")
            .arg("-t")
            .arg(&compressed)
            .status()
            .unwrap();
        assert!(gzip.success());
        let listing = std::process::Command::new("tar")
            .arg("-tzf")
            .arg(&compressed)
            .output()
            .unwrap();
        assert!(listing.status.success());
        let listed = String::from_utf8_lossy(&listing.stdout)
            .lines()
            .filter(|line| line.ends_with(".html") || line.ends_with(".json"))
            .count();
        assert_eq!(listed, FILES);
    }

    fn gunzip(bytes: &[u8]) -> Vec<u8> {
        // GzDecoder reads a single gzip member, as the archive readers do.
        let mut decoded = vec![];
        GzDecoder::new(bytes).read_to_end(&mut decoded).unwrap();
        decoded
    }

    fn compressible(len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| b"<td>candidate</td>\n"[index % 19] ^ ((index / 4099) as u8 & 1))
            .collect()
    }

    #[test]
    fn parallel_gzip_is_one_member_with_the_input_bytes() {
        let block = 1024;
        for len in [
            0,
            1,
            block - 1,
            block,
            block + 1,
            7 * block + 13,
            40 * block,
        ] {
            let input = compressible(len);
            for threads in [1, 3] {
                let mut encoder = ParallelGzEncoder::with_block_size(
                    Vec::new(),
                    Compression::fast(),
                    threads,
                    block,
                )
                .unwrap();
                // Uneven writes, to cross block boundaries in the middle of a write.
                for piece in input.chunks(700) {
                    encoder.write_all(piece).unwrap();
                }
                let compressed = encoder.finish().unwrap();
                assert_eq!(compressed[..2], GZIP_MAGIC);
                assert_eq!(gunzip(&compressed), input, "len {len}, threads {threads}");
            }
        }
    }

    #[test]
    fn a_damaged_parallel_gzip_fails_its_checksum() {
        let input = compressible(10_000);
        let mut encoder =
            ParallelGzEncoder::with_block_size(Vec::new(), Compression::fast(), 2, 1024).unwrap();
        encoder.write_all(&input).unwrap();
        let mut compressed = encoder.finish().unwrap();
        let crc_at = compressed.len() - 8;
        compressed[crc_at] ^= 0xff;
        let mut decoded = vec![];
        assert!(GzDecoder::new(&compressed[..])
            .read_to_end(&mut decoded)
            .is_err());
    }

    #[test]
    fn a_compressed_archive_holds_the_bytes_of_the_plain_archive() {
        let folder = many_small_files(300, 2048);
        let (plain, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
        let (compressed, _, _) = create_archive_from_folder(folder.path(), true).unwrap();
        let (built, _, _) = archive_built_by_entry(folder.path());
        let plain = fs::read(&plain).unwrap();
        assert_eq!(gunzip(&fs::read(&compressed).unwrap()), plain);
        assert_eq!(gunzip(&fs::read(&built).unwrap()), plain);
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
