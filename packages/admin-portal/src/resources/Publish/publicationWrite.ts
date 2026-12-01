// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {EPublishType} from "./EPublishType"

/**
 * Whether the user may generate and publish this kind of publication:
 * `publish-write` covers every publication, `publish-election-write` only an
 * election's own.
 */
export const canWritePublication = (
    holds: (permission: IPermissions) => boolean,
    publishType?: EPublishType
): boolean =>
    holds(IPermissions.PUBLISH_WRITE) ||
    (publishType === EPublishType.Election && holds(IPermissions.PUBLISH_ELECTION_WRITE))
