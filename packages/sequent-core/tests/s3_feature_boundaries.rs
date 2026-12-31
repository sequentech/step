// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
#![cfg(all(
    feature = "s3",
    feature = "keycloak",
    feature = "default_features"
))]
#[path = "support/http.rs"]
mod http;
use http::{Exchange, HttpServer};
use serde_json::json;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Whether this process is the child that [`run_owned_child`] started.
fn is_owned_child() -> bool {
    let (Ok(url), Ok(marker)) = (
        std::env::var("CORE_S3_TEST_URL"),
        std::env::var("CORE_S3_TEST_MARKER"),
    ) else {
        return false;
    };
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        url,
        "owned child fixture"
    );
    true
}

/// Runs `test` again in a child process whose private and public S3
/// endpoints are the given ones, because a process keeps the endpoints that
/// its first S3 client was made for.
fn run_owned_child(test: &str, private_url: &str, public_url: &str) {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("owned-fixture");
    std::fs::write(&marker, private_url).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir.path())
        .env("CORE_S3_TEST_URL", private_url)
        .env("CORE_S3_TEST_MARKER", &marker)
        .env("AWS_REGION", "us-east-1")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .env("AWS_MAX_ATTEMPTS", "1")
        .env("AWS_S3_ACCESS_KEY", "synthetic-access")
        .env("AWS_S3_ACCESS_SECRET", "synthetic-secret")
        .env("AWS_ACCESS_KEY_ID", "synthetic-access")
        .env("AWS_SECRET_ACCESS_KEY", "synthetic-secret")
        .env("AWS_S3_PRIVATE_URI", private_url)
        .env("AWS_S3_PUBLIC_URI", public_url)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("owned S3 fixture exceeded its deadline");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "isolated S3 test failed: {test}");
}

#[test]
fn downloads_reject_truncated_streams_instead_of_returning_partial_files() {
    if is_owned_child() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            use sequent_core::services::s3::{
                get_file_from_s3, get_object_into_temp_file,
            };
            let file = get_object_into_temp_file(
                "bucket",
                "file-ok",
                "download-",
                ".txt",
            )
            .await
            .unwrap();
            assert_eq!(
                std::fs::read(file.path()).unwrap(),
                b"complete payload"
            );
            let bytes = get_file_from_s3("bucket".into(), "bytes-ok".into())
                .await
                .unwrap();
            assert_eq!(bytes, b"complete payload");
            assert!(get_file_from_s3("bucket".into(), "bytes-short".into())
                .await
                .unwrap_err()
                .to_string()
                .contains("Failed to read from S3 download stream"));
            assert!(
                get_object_into_temp_file(
                    "bucket",
                    "file-short",
                    "download-",
                    ".txt"
                )
                .await
                .is_err(),
                "a broken stream must not become a successful partial download"
            );
        });
        return;
    }
    let peer = HttpServer::start(vec![
        Exchange::json("GET", "/bucket/file-ok", 200, json!(null))
            .body("complete payload"),
        Exchange::json("GET", "/bucket/bytes-ok", 200, json!(null))
            .body("complete payload"),
        Exchange::json("GET", "/bucket/bytes-short", 200, json!(null))
            .body("complete payload")
            .truncate_at(4),
        Exchange::json("GET", "/bucket/file-short", 200, json!(null))
            .body("complete payload")
            .truncate_at(4),
    ]);
    run_owned_child(
        "downloads_reject_truncated_streams_instead_of_returning_partial_files",
        &peer.url,
        &peer.url,
    );
    let requests = peer.finish();
    assert_eq!(requests.len(), 4);
    assert!(requests
        .iter()
        .all(|r| r.headers["authorization"].contains("synthetic-access")));
}

/// Files go whole, with their headers, to the endpoint of their bucket:
/// private ones to the server's, public ones to the clients'.
#[test]
fn uploads_send_the_whole_file_to_the_endpoint_of_its_bucket() {
    const CONTENTS: &str = "report contents";
    if is_owned_child() {
        use sequent_core::services::s3::{
            upload_file_to_s3, upload_multipart_data_to_s3,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.txt");
        std::fs::write(&path, CONTENTS).unwrap();
        let upload = |key: &str, is_public: bool, file_name: &str| {
            upload_file_to_s3(
                key.to_string(),
                is_public,
                "bucket".to_string(),
                "text/plain".to_string(),
                dir.path().join(file_name).to_string_lossy().into_owned(),
                Some("max-age=60".to_string()),
                Some("name.txt".to_string()),
            )
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            upload("private-file", false, "report.txt").await.unwrap();
            upload("public-file", true, "report.txt").await.unwrap();
            for (key, uploads) in [("parts-ok", true), ("parts-refused", false)]
            {
                let outcome = upload_multipart_data_to_s3(
                    &path,
                    key.to_string(),
                    false,
                    "bucket".to_string(),
                    "text/plain".to_string(),
                    Some("max-age=60".to_string()),
                    Some("name.txt".to_string()),
                    CONTENTS.len() as u64,
                )
                .await;
                assert_eq!(outcome.is_ok(), uploads, "{key}: {outcome:?}");
            }
            assert!(upload("refused-file", false, "report.txt").await.is_err());
            assert!(upload("no-file", false, "missing.txt").await.is_err());
        });
        return;
    }

    let created = "<InitiateMultipartUploadResult><Bucket>bucket</Bucket>\
        <Key>key</Key><UploadId>upload-1</UploadId>\
        </InitiateMultipartUploadResult>";
    let completed = "<CompleteMultipartUploadResult><Bucket>bucket</Bucket>\
        <Key>key</Key><ETag>whole</ETag></CompleteMultipartUploadResult>";
    let private = HttpServer::start(vec![
        Exchange::json("PUT", "/bucket/private-file", 200, json!(null))
            .body(""),
        Exchange::json("POST", "/bucket/parts-ok", 200, json!(null))
            .body(created),
        Exchange::json("PUT", "/bucket/parts-ok", 200, json!(null))
            .body("")
            .header("ETag", "part-1"),
        Exchange::json("POST", "/bucket/parts-ok", 200, json!(null))
            .body(completed),
        Exchange::json("POST", "/bucket/parts-refused", 200, json!(null))
            .body(created),
        Exchange::json("PUT", "/bucket/parts-refused", 403, json!(null))
            .body(""),
        Exchange::json("PUT", "/bucket/refused-file", 403, json!(null))
            .body(""),
    ]);
    let public = HttpServer::start(vec![Exchange::json(
        "PUT",
        "/bucket/public-file",
        200,
        json!(null),
    )
    .body("")]);
    run_owned_child(
        "uploads_send_the_whole_file_to_the_endpoint_of_its_bucket",
        &private.url,
        &public.url,
    );

    let private = private.finish();
    let public = public.finish();
    assert_eq!((private.len(), public.len()), (7, 1));
    let created_file = [&private[0], &public[0], &private[1]];
    for request in created_file {
        assert_eq!(request.headers["content-type"], "text/plain");
        assert_eq!(request.headers["cache-control"], "max-age=60");
        assert_eq!(
            request.headers["content-disposition"],
            "attachment; filename=\"name.txt\""
        );
    }
    for request in [&private[0], &public[0], &private[2]] {
        assert_eq!(request.method, "PUT");
        assert!(request.body.contains(CONTENTS), "{:?}", request.body);
    }
    let part = private[2].query();
    assert_eq!(part["partNumber"], "1");
    assert_eq!(part["uploadId"], "upload-1");
    assert_eq!(private[3].query()["uploadId"], "upload-1");
    assert!(
        private[3].body.contains("<ETag>part-1</ETag>"),
        "{}",
        private[3].body
    );
}
