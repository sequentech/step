// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {hasGraphQLActionErrorCode} from "@/services/graphqlActionError"
import {ETrusteeKeysErrorCode} from "@/services/serverCustodyErrors"

export const CUSTODY_REQUEST_DOWNLOAD_UNAVAILABLE_ERROR_CODE = "CustodyRequestDownloadUnavailable"

export const isCustodyRequestDownloadUnavailableError = (error: unknown): boolean =>
    hasGraphQLActionErrorCode(error, CUSTODY_REQUEST_DOWNLOAD_UNAVAILABLE_ERROR_CODE)

/** The trustee's keys are not sealed yet: the download is tried again later. */
export const isSealedKeysPendingError = (error: unknown): boolean =>
    hasGraphQLActionErrorCode(error, ETrusteeKeysErrorCode.SealedKeysPending)
