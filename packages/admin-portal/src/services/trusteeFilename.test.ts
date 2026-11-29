// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {sealedTrusteeKeysFilename, trusteeFilename} from "./trusteeFilename"

it.each([
    ["trustee1", "trustee1-private-keys.toml"],
    ["trustee2", "trustee2-private-keys.toml"],
    ["Éva.Trustee", "Éva.Trustee-private-keys.toml"],
    ["alice@example.org", "alice-example.org-private-keys.toml"],
    ["../alice/$()", "alice-private-keys.toml"],
    [" Bob Smith ", "Bob-Smith-private-keys.toml"],
    ["", "trustee-private-keys.toml"],
])("names downloads for %j without path or shell syntax", (name, expected) => {
    expect(trusteeFilename(name, "private-keys.toml")).toBe(expected)
})

it.each([
    ["trustee1", "6f1c-ceremony", "sealed-trustee-keys-trustee1-6f1c-ceremony.json"],
    ["Éva Trustee", "ceremony", "sealed-trustee-keys-Éva-Trustee-ceremony.json"],
    ["", "ceremony", "sealed-trustee-keys-trustee-ceremony.json"],
    ["../alice", "../../", "sealed-trustee-keys-alice.json"],
])("names the sealed keys of %j in ceremony %j safely", (trustee, ceremony, expected) => {
    expect(sealedTrusteeKeysFilename(trustee, ceremony)).toBe(expected)
})
