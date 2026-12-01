// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {latestApplied} from "./contracts"

const row = (status: string, annotations: unknown, created_at = "2028-01-02T03:04:00Z") => ({
    created_at,
    execution_status: status,
    annotations,
})
const applied = (documentId: unknown, outcome = "applied") => ({
    packageSha256: "a".repeat(64),
    documentId,
    application: {outcome},
})

test("the newest application that applied its package and names its document", () => {
    expect(
        latestApplied([
            row("SUCCESS", applied("doc-new", "previewed")), // a preview changes nothing
            row("FAILED", applied("doc-failed", "failed")),
            row("SUCCESS", applied(undefined)), // applied before the document was kept
            row("SUCCESS", applied("doc-applied"), "2028-01-01T00:00:00Z"),
            row("SUCCESS", applied("doc-older"), "2027-12-01T00:00:00Z"),
        ])
    ).toEqual({
        document_id: "doc-applied",
        sha256: "a".repeat(64),
        applied_at: "2028-01-01T00:00:00Z",
    })
})

test("nothing when no application applied a package", () => {
    expect(latestApplied([])).toBeNull()
    expect(latestApplied([row("SUCCESS", null), row("IN_PROGRESS", applied("doc"))])).toBeNull()
})
