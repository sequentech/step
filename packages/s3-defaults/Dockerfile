# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Build context: packages/s3-defaults, after
#   python3 build_manifest.py --repo <step checkout with tags> --ref <tag> --version <tag> --out build
FROM python:3.13-slim

COPY requirements.txt /tmp/requirements.txt
RUN pip install --no-cache-dir -r /tmp/requirements.txt && rm /tmp/requirements.txt

COPY build/ /s3-defaults/
COPY sync.py /usr/local/bin/s3-defaults-sync

RUN chmod 0555 /usr/local/bin/s3-defaults-sync && useradd --uid 10001 --no-create-home s3defaults
USER 10001

ENTRYPOINT ["python3", "/usr/local/bin/s3-defaults-sync"]
