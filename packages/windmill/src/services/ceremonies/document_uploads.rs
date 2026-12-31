// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Uploads a tally's documents to the private bucket, many at the same time.

use crate::services::consolidation::sealing::openssl_enc_size;
use crate::services::file_content::{FileContent, IN_MEMORY_BYTES};
use anyhow::{anyhow, ensure, Context, Result};
use aws_sdk_s3::primitives::ByteStream;
use futures::future::BoxFuture;
use sequent_core::services::s3;
use sequent_core::util::temp_path::get_file_size;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

/// Environment variable with the number of documents uploaded at the same
/// time.
pub const UPLOAD_CONCURRENCY_ENV: &str = "WINDMILL_RESULT_DOCUMENTS_UPLOAD_CONCURRENCY";
/// Most documents are a few kilobytes: an upload is a round trip more than a
/// transfer.
const DEFAULT_UPLOAD_CONCURRENCY: usize = 64;
/// A queued upload holds a path and a key, not the file.
const UPLOAD_QUEUE: usize = 4_096;

/// How much a [`DocumentUploader`] does at once.
#[derive(Debug, Clone, Copy)]
pub struct UploadLimits {
    /// Documents uploaded at the same time.
    pub concurrency: usize,
    /// Bytes of the documents uploaded at the same time. A larger document
    /// is uploaded alone.
    pub in_flight_bytes: u64,
    /// Documents that wait to be uploaded before queuing one more waits.
    pub queue: usize,
}

impl UploadLimits {
    pub fn from_env() -> Self {
        UploadLimits {
            concurrency: concurrency_from(std::env::var(UPLOAD_CONCURRENCY_ENV).ok().as_deref()),
            in_flight_bytes: 16 * IN_MEMORY_BYTES,
            queue: UPLOAD_QUEUE,
        }
    }
}

/// A positive number, or the default.
fn concurrency_from(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse().ok())
        .filter(|concurrency| *concurrency > 0)
        .unwrap_or(DEFAULT_UPLOAD_CONCURRENCY)
}

/// A file to upload as a document.
#[derive(Clone)]
pub struct DocumentUpload {
    key: String,
    name: &'static str,
    media_type: &'static str,
    path: String,
    password: Option<Arc<str>>,
    size: u64,
}

impl DocumentUpload {
    /// The upload of the file at `path`, which is only read, or of a copy
    /// encrypted with `password`.
    pub fn new(
        key: String,
        name: &'static str,
        media_type: &'static str,
        path: &str,
        password: Option<Arc<str>>,
    ) -> Result<Self> {
        let size = get_file_size(path).with_context(|| format!("Error reading {path}"))?;
        Ok(DocumentUpload {
            key,
            name,
            media_type,
            path: path.to_string(),
            size: match password {
                Some(_) => openssl_enc_size(size),
                None => size,
            },
            password,
        })
    }

    /// The size of what is uploaded.
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// Where documents are uploaded to.
pub trait DocumentSink: Send + Sync {
    fn put<'a>(
        &'a self,
        upload: &'a DocumentUpload,
        content: FileContent,
    ) -> BoxFuture<'a, Result<()>>;
}

/// The private bucket, through the client that the process shares.
pub struct S3DocumentSink {
    bucket: String,
}

impl S3DocumentSink {
    pub fn new() -> Result<Self> {
        Ok(S3DocumentSink {
            bucket: s3::get_private_bucket()?,
        })
    }
}

impl DocumentSink for S3DocumentSink {
    fn put<'a>(
        &'a self,
        upload: &'a DocumentUpload,
        content: FileContent,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match content {
                FileContent::InMemory(body) => {
                    s3::get_shared_s3_client(s3::S3Endpoint::Server)
                        .await
                        .context("Error getting s3 client")?
                        .put_object()
                        .bucket(&self.bucket)
                        .key(&upload.key)
                        .content_type(upload.media_type)
                        .content_disposition(format!("attachment; filename=\"{}\"", upload.name))
                        .body(ByteStream::from(body))
                        .send()
                        .await
                        .context("Failed uploading file to s3")?;
                }
                FileContent::OnDisk { path, temporary } => {
                    s3::upload_file_to_s3(
                        upload.key.clone(),
                        /* is_public */ false,
                        self.bucket.clone(),
                        upload.media_type.to_string(),
                        path.to_string_lossy().to_string(),
                        /* cache_control */ None,
                        Some(upload.name.to_string()),
                    )
                    .await
                    .context("Failed uploading file to s3")?;
                    drop(temporary);
                }
            }
            Ok(())
        })
    }
}

/// Reads a document, encrypts it when it has a password, and uploads it.
/// Fails when its size isn't the one that was announced.
pub async fn upload_document(sink: &dyn DocumentSink, upload: DocumentUpload) -> Result<u64> {
    let (path, password) = (upload.path.clone(), upload.password.clone());
    let content = tokio::task::spawn_blocking(move || {
        FileContent::read(Path::new(&path), password.as_deref())
    })
    .await
    .context("Error reading a document")??;
    let size = content.size()?;
    ensure!(
        size == upload.size,
        "{} changed while it was saved: {size} bytes instead of {}",
        upload.path,
        upload.size
    );
    sink.put(&upload, content)
        .await
        .with_context(|| format!("Error uploading {}", upload.path))?;
    Ok(size)
}

/// A task that is aborted when its handle is dropped, so that a failed tally
/// doesn't leave it running.
pub struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    pub fn new(task: JoinHandle<T>) -> Self {
        AbortOnDrop(task)
    }

    pub async fn join(mut self) -> Result<T> {
        (&mut self.0).await.context("A background task failed")
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What a [`DocumentUploader`] uploaded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UploadTotals {
    pub documents: u64,
    pub bytes: u64,
}

/// Uploads documents in the background while more are queued. The first
/// upload that fails stops the others and fails the next
/// [`DocumentUploader::send`], or [`DocumentUploader::finish`]. Dropping it
/// aborts the uploads.
pub struct DocumentUploader {
    queue: mpsc::Sender<DocumentUpload>,
    /// `None` once it stopped before [`DocumentUploader::finish`].
    task: Option<AbortOnDrop<Result<UploadTotals>>>,
}

impl DocumentUploader {
    pub fn start(sink: Arc<dyn DocumentSink>, limits: UploadLimits) -> Self {
        let (queue, queued) = mpsc::channel(limits.queue.max(1));
        DocumentUploader {
            queue,
            task: Some(AbortOnDrop::new(tokio::spawn(upload_queued(
                queued, sink, limits,
            )))),
        }
    }

    /// Queues a document. Waits only while the queue is full.
    pub async fn send(&mut self, upload: DocumentUpload) -> Result<()> {
        if self.queue.send(upload).await.is_ok() {
            return Ok(());
        }
        let stopped = match self.task.take() {
            Some(task) => task.join().await?.err(),
            None => None,
        };
        Err(stopped.unwrap_or_else(uploads_stopped))
    }

    /// Waits for every queued upload.
    pub async fn finish(self) -> Result<UploadTotals> {
        let DocumentUploader { queue, task } = self;
        drop(queue);
        task.ok_or_else(uploads_stopped)?.join().await?
    }
}

fn uploads_stopped() -> anyhow::Error {
    anyhow!("The document uploads stopped")
}

async fn upload_queued(
    mut queued: mpsc::Receiver<DocumentUpload>,
    sink: Arc<dyn DocumentSink>,
    limits: UploadLimits,
) -> Result<UploadTotals> {
    let mut uploads: JoinSet<Result<u64>> = JoinSet::new();
    let mut totals = UploadTotals::default();
    let mut in_flight_bytes = 0;
    let mut next: Option<DocumentUpload> = None;
    let mut queue_is_open = true;
    loop {
        let fits = |upload: &mut DocumentUpload| {
            uploads.is_empty() || in_flight_bytes + upload.size <= limits.in_flight_bytes
        };
        if let Some(upload) = next.take_if(fits) {
            in_flight_bytes += upload.size;
            let sink = Arc::clone(&sink);
            uploads.spawn(async move { upload_document(sink.as_ref(), upload).await });
        }
        if !queue_is_open && next.is_none() && uploads.is_empty() {
            return Ok(totals);
        }
        tokio::select! {
            Some(uploaded) = uploads.join_next(), if !uploads.is_empty() => {
                let bytes = uploaded.map_err(|error| anyhow!("An upload failed: {error}"))??;
                in_flight_bytes -= bytes;
                totals.documents += 1;
                totals.bytes += bytes;
            }
            upload = queued.recv(),
                if queue_is_open && next.is_none() && uploads.len() < limits.concurrency.max(1) =>
            {
                queue_is_open = upload.is_some();
                next = upload;
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;
    use std::collections::HashMap;
    use std::fs;
    use std::io::Read;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::sync::Semaphore;

    const PASSWORD: &str = "a password";

    /// An upload as a bucket receives it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Received {
        pub key: String,
        pub name: &'static str,
        pub media_type: &'static str,
        pub body: Vec<u8>,
        /// The file it was read from, unless it was held in memory.
        pub file: Option<PathBuf>,
    }

    /// Keeps what is uploaded.
    #[derive(Default)]
    pub struct RecordingSink {
        pub received: Mutex<Vec<Received>>,
        /// Refuses the uploads with this key.
        refused_key: Option<String>,
        /// Each upload waits for one of its permits, when there is one.
        release: Option<Semaphore>,
        running: Mutex<Running>,
    }

    #[derive(Debug, Default, Clone, Copy)]
    struct Running {
        uploads: usize,
        most_uploads: usize,
        bytes: usize,
        most_bytes: usize,
    }

    impl RecordingSink {
        pub fn refusing(key: &str) -> Self {
            RecordingSink {
                refused_key: Some(key.to_string()),
                ..Default::default()
            }
        }

        fn held() -> Self {
            RecordingSink {
                release: Some(Semaphore::new(0)),
                ..Default::default()
            }
        }

        fn sorted(&self) -> Vec<Received> {
            let mut received = self.received.lock().unwrap().clone();
            received.sort_by(|left, right| left.key.cmp(&right.key));
            received
        }
    }

    impl DocumentSink for RecordingSink {
        fn put<'a>(
            &'a self,
            upload: &'a DocumentUpload,
            content: FileContent,
        ) -> BoxFuture<'a, Result<()>> {
            Box::pin(async move {
                let mut body = vec![];
                content.reader()?.read_to_end(&mut body)?;
                {
                    let mut running = self.running.lock().unwrap();
                    running.uploads += 1;
                    running.bytes += body.len();
                    running.most_uploads = running.most_uploads.max(running.uploads);
                    running.most_bytes = running.most_bytes.max(running.bytes);
                }
                match &self.release {
                    Some(release) => release.acquire().await?.forget(),
                    // Lets the other uploads start.
                    None => tokio::time::sleep(Duration::from_millis(2)).await,
                }
                {
                    let mut running = self.running.lock().unwrap();
                    running.uploads -= 1;
                    running.bytes -= body.len();
                }
                ensure!(
                    self.refused_key.as_ref() != Some(&upload.key),
                    "upload refused"
                );
                self.received.lock().unwrap().push(Received {
                    key: upload.key.clone(),
                    name: upload.name,
                    media_type: upload.media_type,
                    body,
                    file: match content {
                        FileContent::InMemory(_) => None,
                        FileContent::OnDisk { path, .. } => Some(path),
                    },
                });
                Ok(())
            })
        }
    }

    pub fn decrypted(body: &[u8], password: &str) -> Vec<u8> {
        let folder = tempfile::tempdir().unwrap();
        let (encrypted, plain) = (folder.path().join("encrypted"), folder.path().join("plain"));
        fs::write(&encrypted, body).unwrap();
        decrypt_file_aes_256_cbc(
            &encrypted.to_string_lossy(),
            &plain.to_string_lossy(),
            password,
        )
        .unwrap();
        fs::read(plain).unwrap()
    }

    const LIMITS: UploadLimits = UploadLimits {
        concurrency: 4,
        in_flight_bytes: 1024 * 1024,
        queue: 8,
    };

    /// `count` files of different contents, of `size` bytes or a few more.
    fn files(folder: &Path, count: usize, size: usize) -> Vec<String> {
        (0..count)
            .map(|index| {
                let path = folder.join(format!("{index}.json"));
                let content: Vec<u8> = (0..size + index % 5)
                    .map(|byte| ((byte * 7 + index) % 251) as u8)
                    .collect();
                fs::write(&path, content).unwrap();
                path.to_string_lossy().to_string()
            })
            .collect()
    }

    fn upload_of(path: &str, password: Option<&str>) -> DocumentUpload {
        DocumentUpload::new(
            format!("key of {path}"),
            "report.json",
            "application/json",
            path,
            password.map(Arc::from),
        )
        .unwrap()
    }

    async fn upload_all(
        sink: &Arc<RecordingSink>,
        uploads: Vec<DocumentUpload>,
        limits: UploadLimits,
    ) -> Result<UploadTotals> {
        let mut uploader = DocumentUploader::start(sink.clone(), limits);
        for upload in uploads {
            uploader.send(upload).await?;
        }
        uploader.finish().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn every_document_is_uploaded_as_its_file_is() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 100, 200);
        let sink = Arc::new(RecordingSink::default());
        let uploads = files.iter().map(|path| upload_of(path, None)).collect();
        let totals = upload_all(&sink, uploads, LIMITS).await.unwrap();

        let mut expected: Vec<Received> = files
            .iter()
            .map(|path| Received {
                key: format!("key of {path}"),
                name: "report.json",
                media_type: "application/json",
                body: fs::read(path).unwrap(),
                file: None,
            })
            .collect();
        expected.sort_by(|left, right| left.key.cmp(&right.key));
        assert_eq!(sink.sorted(), expected);
        assert_eq!(
            totals,
            UploadTotals {
                documents: 100,
                bytes: 100 * 200 + 20 * (1 + 2 + 3 + 4),
            }
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_encrypted_document_has_the_announced_size_and_decrypts_to_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 20, 14);
        let contents: HashMap<String, Vec<u8>> = files
            .iter()
            .map(|path| (format!("key of {path}"), fs::read(path).unwrap()))
            .collect();
        let uploads: Vec<DocumentUpload> = files
            .iter()
            .map(|path| upload_of(path, Some(PASSWORD)))
            .collect();
        let sizes: HashMap<String, u64> = uploads
            .iter()
            .map(|upload| (upload.key.clone(), upload.size()))
            .collect();
        let sink = Arc::new(RecordingSink::default());
        upload_all(&sink, uploads, LIMITS).await.unwrap();

        let received = sink.sorted();
        assert_eq!(received.len(), 20);
        for upload in received {
            assert_eq!(upload.body.len() as u64, sizes[&upload.key]);
            assert_eq!(decrypted(&upload.body, PASSWORD), contents[&upload.key]);
        }
        for path in &files {
            assert_eq!(fs::read(path).unwrap(), contents[&format!("key of {path}")]);
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 20);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_large_document_is_uploaded_from_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("large.json");
        fs::File::create(&path)
            .unwrap()
            .set_len(IN_MEMORY_BYTES + 1)
            .unwrap();
        let path = path.to_string_lossy().to_string();

        let sink = Arc::new(RecordingSink::default());
        let uploads = vec![upload_of(&path, None), upload_of(&path, Some(PASSWORD))];
        let sizes: Vec<u64> = uploads.iter().map(DocumentUpload::size).collect();
        for upload in uploads {
            upload_all(&sink, vec![upload], LIMITS).await.unwrap();
        }
        let received = sink.received.lock().unwrap().clone();
        assert_eq!(received[0].file, Some(PathBuf::from(&path)));
        assert_eq!(received[0].body.len() as u64, sizes[0]);
        assert_eq!(received[1].body.len() as u64, sizes[1]);
        let copy = received[1].file.clone().unwrap();
        assert_ne!(copy, PathBuf::from(&path));
        assert!(!copy.exists(), "the encrypted copy is removed");
        assert!(Path::new(&path).is_file());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn uploads_stay_within_the_limits() {
        let folder = tempfile::tempdir().unwrap();
        let mut files = files(folder.path(), 40, 100);
        let larger_than_the_budget = folder.path().join("large.json");
        fs::write(&larger_than_the_budget, vec![7u8; 1_000]).unwrap();
        files.insert(10, larger_than_the_budget.to_string_lossy().to_string());
        let uploads =
            || -> Vec<DocumentUpload> { files.iter().map(|path| upload_of(path, None)).collect() };

        let sink = Arc::new(RecordingSink::default());
        let by_count = UploadLimits {
            concurrency: 3,
            ..LIMITS
        };
        upload_all(&sink, uploads(), by_count).await.unwrap();
        assert_eq!(sink.received.lock().unwrap().len(), 41);
        let most = sink.running.lock().unwrap().most_uploads;
        assert!((2..=3).contains(&most), "{most}");

        let sink = Arc::new(RecordingSink::default());
        let by_bytes = UploadLimits {
            concurrency: 64,
            in_flight_bytes: 320,
            ..LIMITS
        };
        upload_all(&sink, uploads(), by_bytes).await.unwrap();
        assert_eq!(sink.received.lock().unwrap().len(), 41);
        let running = *sink.running.lock().unwrap();
        assert_eq!(running.most_bytes, 1_000, "the large one goes alone");
        assert!((2..=3).contains(&running.most_uploads), "{running:?}");
    }

    #[tokio::test]
    async fn queuing_does_not_wait_for_uploads() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 20, 10);
        let sink = Arc::new(RecordingSink::held());
        let limits = UploadLimits {
            queue: files.len(),
            ..LIMITS
        };
        let mut uploader = DocumentUploader::start(sink.clone(), limits);
        for path in &files {
            tokio::time::timeout(
                Duration::from_secs(30),
                uploader.send(upload_of(path, None)),
            )
            .await
            .expect("queuing a document waited for an upload")
            .unwrap();
        }
        assert!(sink.received.lock().unwrap().is_empty());

        sink.release.as_ref().unwrap().add_permits(files.len());
        let totals = uploader.finish().await.unwrap();
        assert_eq!(totals.documents, 20);
        assert_eq!(sink.received.lock().unwrap().len(), 20);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_upload_stops_the_uploads_and_says_why() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 50, 10);
        let sink = Arc::new(RecordingSink::refusing(&format!("key of {}", files[3])));
        let refused = format!("Error uploading {}: upload refused", files[3]);
        let uploads = files.iter().map(|path| upload_of(path, None)).collect();
        let error = upload_all(&sink, uploads, LIMITS).await.unwrap_err();
        assert_eq!(format!("{error:#}"), refused);
        assert!(sink.received.lock().unwrap().len() < 49);

        // The error is told once; later calls still fail.
        let mut uploader = DocumentUploader::start(sink.clone(), LIMITS);
        uploader.send(upload_of(&files[3], None)).await.unwrap();
        let error = loop {
            if let Err(error) = uploader.send(upload_of(&files[0], None)).await {
                break error;
            }
        };
        assert_eq!(format!("{error:#}"), refused);
        let later = uploader.send(upload_of(&files[0], None)).await;
        assert_eq!(
            later.unwrap_err().to_string(),
            "The document uploads stopped"
        );
        assert!(uploader.finish().await.is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_changes_or_disappears_while_it_waits_fails_the_uploads() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 2, 10);
        let uploads: Vec<DocumentUpload> = files.iter().map(|path| upload_of(path, None)).collect();
        fs::write(&files[0], "longer than when it was queued").unwrap();
        fs::remove_file(&files[1]).unwrap();
        let sink = Arc::new(RecordingSink::default());
        for (upload, expected) in uploads
            .into_iter()
            .zip(["changed while it was saved", "1.json"])
        {
            let error = upload_all(&sink, vec![upload], LIMITS).await.unwrap_err();
            assert!(error.to_string().contains(expected), "{error:#}");
        }
        assert!(sink.received.lock().unwrap().is_empty());
        assert!(DocumentUpload::new(String::new(), "", "", &files[1], None).is_err());
    }

    #[tokio::test]
    async fn dropping_the_uploader_aborts_the_uploads() {
        let folder = tempfile::tempdir().unwrap();
        let files = files(folder.path(), 1, 10);
        let sink = Arc::new(RecordingSink::held());
        let mut uploader = DocumentUploader::start(sink.clone(), LIMITS);
        uploader.send(upload_of(&files[0], None)).await.unwrap();
        while sink.running.lock().unwrap().uploads == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        drop(uploader);
        let aborted = async {
            while Arc::strong_count(&sink) > 1 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), aborted)
            .await
            .expect("the uploads go on");
        assert!(sink.received.lock().unwrap().is_empty());
    }

    #[test]
    fn the_concurrency_is_a_positive_number_or_sixty_four() {
        for value in [None, Some(""), Some("0"), Some("-3"), Some("many")] {
            assert_eq!(concurrency_from(value), 64, "{value:?}");
        }
        assert_eq!(concurrency_from(Some(" 4 ")), 4);
        let limits = UploadLimits::from_env();
        assert!(limits.concurrency > 0);
        assert_eq!(limits.in_flight_bytes, 256 * 1024 * 1024);
    }
}
