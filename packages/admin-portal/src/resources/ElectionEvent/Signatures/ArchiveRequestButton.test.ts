// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {SigningRequestStatus} from "@/lib/signing/types"
import {ArchiveChange, archiveChangeOf} from "./ArchiveRequestButton"

const ARCHIVED_AT = "2028-05-08T09:00:00Z"

describe("archiveChangeOf", () => {
    it("offers archiving only for a request that can no longer move", () => {
        for (const status of [
            SigningRequestStatus.Executed,
            SigningRequestStatus.Cancelled,
            SigningRequestStatus.Expired,
            SigningRequestStatus.Failed,
        ]) {
            expect(archiveChangeOf({status, archived_at: null})).toBe(ArchiveChange.Archive)
        }
        for (const status of [SigningRequestStatus.Waiting, SigningRequestStatus.Completed]) {
            expect(archiveChangeOf({status, archived_at: null})).toBeNull()
        }
    })

    it("offers restoring an archived request", () => {
        expect(
            archiveChangeOf({status: SigningRequestStatus.Executed, archived_at: ARCHIVED_AT})
        ).toBe(ArchiveChange.Unarchive)
    })

    it("offers nothing for a row marked archived that is not final", () => {
        expect(
            archiveChangeOf({status: SigningRequestStatus.Waiting, archived_at: ARCHIVED_AT})
        ).toBeNull()
    })

    it("sends the changes the archive route reads", () => {
        expect(Object.values(ArchiveChange)).toEqual(["archive", "unarchive"])
    })
})
