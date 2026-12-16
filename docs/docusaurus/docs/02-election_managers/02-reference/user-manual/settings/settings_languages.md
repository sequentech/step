---
id: settings_languages
title: Languages
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Manage language options for the Tenant in the Admin Portal.

- Use radio buttons to select the languages available.
- Set the default language by selecting **Default** next to the appropriate language.
- **Language Detection Policy**:
  - **Browser Detect**: The default language will be determined by the browser.
  - **Force Default**: The default language will be the one selected as **Default**.
- **Timezone for tenant logs**: The timezone in which [Settings > Logs](settings_logs.md) shows its
  entries and reads its date ranges. It is UTC until another one is chosen. Entries are stored in UTC,
  so changing it does not change them. A configuration package can also set it: the tenant settings
  it carries take an IANA zone name as `logs_timezone`, such as `Asia/Manila`.
