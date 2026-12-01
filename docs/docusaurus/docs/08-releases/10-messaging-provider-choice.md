---
id: messaging-provider-choice
title: Messaging provider cutover
---
<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Messaging provider cutover

Messaging accounts can select the real provider or the deployment's local
provider. Configure `MESSAGING_FAKE_PROVIDER_URL` and the same
`MESSAGING_PROVIDERS` policy on Harvest, Windmill, and beat. Upgrade the three
services together. The old Meta, Infobip, and AWS address overrides have been
removed.

Step keeps existing accounts as stored. Under the default `ANY` policy, old
accounts use their saved real address or the provider default. In **Settings >
Messaging**, select **Use the local provider** on each account that should keep
simulating. Recheck accounts intended to send for real before resuming sends
if the previous check ran under an override. This also applies to local
accounts with an Infobip address such as `https://x1z9yq.api.infobip.com`.

An Airgap site with no explicit or saved mode uses `ANY`. Real accounts can
reach their providers when the internet window opens. A saved or explicitly
selected `MESSAGING=simulated` uses `FAKE_ONLY`. On Airgap, Keycloak hands
email and SMS codes to Harvest, which sends them through the event's
configured messaging accounts.
