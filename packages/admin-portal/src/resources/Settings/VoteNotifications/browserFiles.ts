// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {IPermissions} from "@/types/keycloak"

export const PEM_MIME_TYPE = "application/x-pem-file"
export const JWS_MIME_TYPE = "application/jose"

/** The Apollo context of every vote notification operation. */
export const VOTE_NOTIFICATION_REQUEST_CONTEXT = {
    headers: {
        "x-hasura-role": IPermissions.VOTE_NOTIFICATION_WRITE,
    },
}

/** Saves a text as a file through the browser. */
export const downloadTextFile = (fileName: string, text: string, mimeType: string) => {
    const url = window.URL.createObjectURL(new Blob([text], {type: mimeType}))
    const link = document.createElement("a")
    link.href = url
    link.setAttribute("download", fileName)
    link.click()
    window.setTimeout(() => window.URL.revokeObjectURL(url))
}
