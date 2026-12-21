// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {ISigningRequestListRow} from "@/lib/signing/types"
import {isArchivable, isArchived} from "./signingSettings"

/** What the archive route does to a request (sequentech/meta#15517). */
export enum ArchiveChange {
    Archive = "archive",
    Unarchive = "unarchive",
}

/** The change the button makes to `request`, or null when it can make none. */
export const archiveChangeOf = (
    request: Pick<ISigningRequestListRow, "status" | "archived_at">
): ArchiveChange | null => {
    if (!isArchivable(request)) return null
    return isArchived(request) ? ArchiveChange.Unarchive : ArchiveChange.Archive
}
