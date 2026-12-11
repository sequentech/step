// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EVoterviewTransportPolicy} from "@/queries/VoterviewConnection"

export interface VoterviewConnectionForm {
    url: string
    usr: string
    psw: string
    transport_policy: EVoterviewTransportPolicy
}

export type VoterviewConnectionValidationError = "fieldsRequired" | "invalidUrl" | "httpsRequired"

/**
 * Mirrors the checks of `VoterviewConnection::validate` in
 * `windmill/src/services/datafix/voterview_connection.rs`.
 */
export const validateVoterviewConnection = (
    connection: VoterviewConnectionForm
): VoterviewConnectionValidationError | undefined => {
    if (!connection.url.trim() || !connection.usr.trim() || !connection.psw.trim()) {
        return "fieldsRequired"
    }
    let protocol: string
    try {
        protocol = new URL(connection.url.trim()).protocol
    } catch {
        return "invalidUrl"
    }
    if (protocol === "https:") {
        return undefined
    }
    if (protocol !== "http:") {
        return "invalidUrl"
    }
    return connection.transport_policy === EVoterviewTransportPolicy.ALLOW_PLAINTEXT
        ? undefined
        : "httpsRequired"
}
