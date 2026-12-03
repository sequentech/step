// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {latestApplied} from "./contracts"
import {LATEST_APPLIED_PACKAGE} from "@/queries/PluginPlatform"

let next = 0
const row = (status: string, annotations: unknown, created_at = "2028-01-02T03:04:00Z") => ({
    id: `task-${++next}`,
    created_at,
    execution_status: status,
    annotations,
})
const applied = (documentId: unknown, outcome = "applied") => ({
    packageSha256: "a".repeat(64),
    documentId,
    application: {outcome},
})

test("the receipt of the newest application that applied its package and kept its document", () => {
    const failed = Array.from({length: 12}, () => row("FAILED", applied("doc", "failed")))
    const receipt = row("SUCCESS", applied("doc-applied"), "2028-01-01T00:00:00Z")
    expect(
        latestApplied([
            ...failed, // more newer failed runs than Settings' history shows
            row("SUCCESS", applied("doc-new", "previewed")), // a preview changes nothing
            row("SUCCESS", applied(undefined)), // applied before the document was kept
            receipt,
            row("SUCCESS", applied("doc-older"), "2027-12-01T00:00:00Z"),
        ])
    ).toEqual({
        task_id: receipt.id,
        sha256: "a".repeat(64),
        applied_at: "2028-01-01T00:00:00Z",
    })
})

test("nothing when no application applied a package", () => {
    expect(latestApplied([])).toBeNull()
    expect(latestApplied([row("SUCCESS", null), row("IN_PROGRESS", applied("doc"))])).toBeNull()
})

test("the server picks the newest eligible application, however many runs follow it", () => {
    const query = (LATEST_APPLIED_PACKAGE.loc?.source.body ?? "").replace(/\s+/g, " ")
    for (const condition of [
        "tenant_id: {_eq: $tenantId}",
        'type: {_eq: "APPLY_CONFIGURATION_PACKAGE"}',
        'execution_status: {_eq: "SUCCESS"}',
        '_contains: {application: {outcome: "applied"}}',
        '_has_key: "documentId"',
        "order_by: {created_at: desc}",
        "limit: 1",
    ]) {
        expect(query).toContain(condition)
    }
})
