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

/**
 * Whether the user may use a Publish screen action that has its own UI
 * permission (`publish-create`, `publish-regenerate`, `publish-changes`).
 * An election's own publisher (`publish-election-write`) may also use it on
 * that election's Publish tab: the routes behind these actions already
 * accept that permission for the election's own publication, scoped by its
 * permission labels, and refuse the whole event's. Nothing else widens.
 */
export const canUsePublishAction = (
    holds: (permission: IPermissions) => boolean,
    action: IPermissions,
    publishType?: EPublishType
): boolean =>
    holds(action) ||
    (publishType === EPublishType.Election && holds(IPermissions.PUBLISH_ELECTION_WRITE))
