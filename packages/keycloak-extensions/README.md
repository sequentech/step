<!--
 SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# Sequent Keycloak Extensions

This package contains all Sequent Keycloak extensions. To build, just execute
in this folder:

```bash
mvn clean package
```

`.mvn/maven.config` makes Maven retry a refused download, such as Maven
Central's `429 Too Many Requests`, 6 times over about 3.5 minutes instead of
3 times over 30 seconds.

## Tests

See the [extension testing guide](../../docs/docusaurus/docs/07-developers/03-development-environment/testing/keycloak-extensions.md).
