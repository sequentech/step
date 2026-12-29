---
id: uploaded_files_check
title: Check of Uploaded Files
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Check of Uploaded Files

A file uploaded by a user can't be imported, downloaded or shown to voters until the platform has checked it.

## How it works

1. `get_upload_url` registers the document and returns a URL to upload the file to. The URL writes to `pending-uploads/` in the private bucket, also for public files.
2. `check_uploaded_document` copies the file, checks it and, if it is accepted, stores that same copy where the platform reads it. A refused file is deleted.
3. An import that finds a file nobody asked to check checks it first.

Uploading another file to the same URL after the check changes nothing. Files made by the platform, such as reports and exports, and files uploaded before this check existed aren't checked.

## What is checked

| Check | Refused |
|---|---|
| Size | Files over `DOCUMENT_UPLOAD_MAX_BYTES` |
| Type | Programs, always. Scripts and installers, when the type is clear. Types that don't fit the purpose of the upload |
| Malware | Files in which ClamAV finds malware, and files too large for it to scan whole |

The type is found from the content with [Magika](https://github.com/google/magika), which runs inside the process. The name of the file and the type stated by the browser aren't trusted.

| Upload | Accepted types |
|---|---|
| Imports | Text formats such as CSV, JSON and XML, spreadsheets, `.zip` and `.ezip` archives |
| Images | PNG, JPEG, GIF, WebP, SVG without scripts, and other image formats |
| Support materials | Images, PDF, audio, video, office documents and plain text |
| Signing keys | A private key in PEM or PKCS#12 format |

A signing key is never sent to the malware scanner and can't be downloaded as a document. The private keys that trustees use in the key and tally ceremonies aren't uploaded as documents, so this check doesn't apply to them.

The password of an encrypted `.ezip` file is only known when it is imported. Its content is checked then.

## Settings

Set them in both harvest and windmill.

| Variable | Default | Meaning |
|---|---|---|
| `DOCUMENT_UPLOAD_MAX_BYTES` | 5 GiB | Largest file accepted |
| `CLAMD_ADDRESS` | empty | `host:port` of ClamAV's `clamd`. When empty, there is no malware scan |
| `CLAMD_TIMEOUT_SECS` | 300 | Time for a whole scan |

## Malware scan

When `CLAMD_ADDRESS` is set, a file is only accepted with a clean answer from `clamd`. If `clamd` is down, too slow or gives an answer that isn't understood, the file stays pending and can be checked again later.

Run `clamd` with these limits, and give it memory for its signatures, which take more than 1 GB:

```
StreamMaxLength 2000M
MaxFileSize 2000M
MaxScanSize 2000M
AlertExceedsMax yes
```

Keep `MaxFileSize` equal to `MaxScanSize`, and `AlertExceedsMax` on. Otherwise `clamd` skips large files inside an archive and answers that the archive is clean. Files over these limits are refused as too large to scan. `clamd` can't scan files over 2 GB.

The files travel to `clamd` without encryption, and it has no authentication: allow only harvest and windmill to reach it, over a private network. Keep its signatures up to date with `freshclam`.

In the development environment, add `clamav` to `COMPOSE_PROFILES` and set `CLAMD_ADDRESS=clamav:3310`.

## Storage

- harvest and windmill need access to read, write and delete objects under `pending-uploads/` in the private bucket.
- Add a lifecycle rule that deletes the objects under `pending-uploads/` after one day. They are uploads that were never checked.
- harvest and windmill need temporary disk space for the files they check. A harvest process checks up to four at a time.
