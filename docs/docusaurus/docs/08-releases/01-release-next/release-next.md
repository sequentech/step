---
id: release-next
title: Next release
---
<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->
# Next release

## Security

### Uploaded files are checked before they are used

Every file uploaded from the Admin Portal, `step-cli` or the API is now checked before it can be imported, downloaded or shown to voters. The platform looks at the size of the file, at its type as the content shows it, whatever its name says, and, if the deployment runs ClamAV, scans it for malware. The Admin Portal shows that the file is being checked and why it is refused. [Check of uploaded files](../../05-reference/09-uploaded-files-check.md).

## Before upgrading

- **Order:** update windmill first, then harvest, then apply the Hasura metadata, then update the Admin Portal. There is no database migration.
- **Open Admin Portal tabs:** reload them. A tab from before the upgrade doesn't ask for the check, so the images and support materials it uploads aren't published. Its imports still work.
- **API clients:** call `check_uploaded_document` after uploading a file. Imports still work without it, as the file is checked when the import reads it, but public files are published only by this call.
- **`step-cli`:** the new version needs the new backend.
- **Refused files:** programs, scripts, HTML support materials and SVG images with scripts are refused, also inside an imported election event. Files uploaded before the upgrade aren't checked and still work.
- **Disk:** harvest and windmill keep a temporary copy of each file they check. Each process checks up to four at a time for the portal.
- **S3 lifecycle:** add a rule that deletes objects under `pending-uploads/` in the private bucket after one day. They are uploads that were never checked.
- **ClamAV (optional):** without `CLAMD_ADDRESS` the malware scan is skipped. To enable it, see [Malware scan](../../05-reference/09-uploaded-files-check.md#malware-scan).
