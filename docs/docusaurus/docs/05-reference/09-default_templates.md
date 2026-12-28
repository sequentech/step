---
id: default_templates
title: Default Templates in Object Storage
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Each deployment keeps two sets of Step files in its object storage, and both change
between releases:

- the report and document templates, in the public bucket under `public-assets/`;
- from v10.0.0, the default tenant and election-event Keycloak realms, in the private
  bucket under `defaults/keycloak/`, which windmill reads through
  `KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY` and `KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY`.

## The `s3-defaults` image

Every release publishes `s3-defaults:<version>`, which holds that version's files and
a sync. Run it before the services of the same version start, for example as an init
container of windmill with the same tag:

```yaml
initContainers:
  - name: s3-defaults
    image: <registry>/s3-defaults:<version>
    env:
      - name: S3_DEFAULTS_PUBLIC_TARGET
        value: <bucket>/public            # or the public bucket on MinIO
      - name: S3_DEFAULTS_PRIVATE_TARGET
        value: <bucket>/election-event-documents
```

The targets are `bucket[/prefix]` and must point where windmill reads
(`AWS_S3_PUBLIC_BUCKET`, `AWS_S3_BUCKET` and the S3 URIs). Set
`S3_DEFAULTS_ENDPOINT_URL` for MinIO. Credentials come from the standard AWS chain
of the pod or container.

## What the sync changes

The sync records what it wrote in `defaults/.state.json` in the private bucket and:

- uploads missing files and replaces the ones it wrote before, if nobody changed them;
- on its first run, replaces a file only if it matches the file of an earlier release;
- keeps any file edited by hand and lists it as `customized` in its log and in the state;
- deletes a file a release removed only if it is still the one it wrote;
- creates `certs.json` with an empty key set if it is missing, and otherwise leaves it
  to Keycloak.

To replace a customized file with the release's version, list it in
`S3_DEFAULTS_FORCE_PATHS` (comma-separated, as shown in the log, e.g.
`public/public-assets/electoral_results_system.hbs`). Updating the realm templates
does not change realms that already exist.

Access errors stop the sync with a non-zero exit, so an init container keeps the
service from starting without its templates. Several pods may run it at once: the
state is written with a conditional write, and the others see the version already
applied.
