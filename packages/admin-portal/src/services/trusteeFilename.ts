// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

const FALLBACK_TRUSTEE_NAME = "trustee"
const SEALED_TRUSTEE_KEYS_FILENAME_PREFIX = "sealed-trustee-keys"

const safeName = (value: string): string =>
    value.replace(new RegExp("[^\\p{L}\\p{N}._-]+", "gu"), "-").replace(/^[._-]+|[._-]+$/g, "")

/** Prefix trustee downloads with an identity safe for filenames and command examples. */
export const trusteeFilename = (trustee: string, artifact: string): string =>
    `${safeName(trustee) || FALLBACK_TRUSTEE_NAME}-${artifact}`

/** Name a sealed keys file after its trustee and keys ceremony, so that a
 * member keeping several can tell them apart. */
export const sealedTrusteeKeysFilename = (trustee: string, keysCeremonyId: string): string =>
    [
        SEALED_TRUSTEE_KEYS_FILENAME_PREFIX,
        safeName(trustee) || FALLBACK_TRUSTEE_NAME,
        safeName(keysCeremonyId),
    ]
        .filter(Boolean)
        .join("-") + ".json"
