// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {buildPreviewPublicationUrl, PreviewPublicationIds} from "./previewPublicationUrl"

const BUCKET = "https://bucket.example.test/public/"

const VALID: Required<PreviewPublicationIds> = {
    tenantId: "11111111-2222-4333-8444-555555555555",
    documentId: "AAAAAAAA-bbbb-4CCC-8ddd-EEEEEEEEEEEE",
    areaId: "00000000-0000-4000-8000-000000000001",
    publicationId: "99999999-8888-4777-a666-555555555555",
}

describe("buildPreviewPublicationUrl", () => {
    it("builds the unchanged preview link for valid IDs, preserving casing and prefix", () => {
        expect(buildPreviewPublicationUrl(BUCKET, VALID)).toBe(
            "https://bucket.example.test/public/" +
                "tenant-11111111-2222-4333-8444-555555555555/" +
                "document-AAAAAAAA-bbbb-4CCC-8ddd-EEEEEEEEEEEE/" +
                "99999999-8888-4777-a666-555555555555.json"
        )
    })

    const invalidValues: Array<[string, string | undefined]> = [
        ["missing", undefined],
        ["empty", ""],
        ["not a uuid", "not-a-uuid"],
        ["ungrouped hex", "11111111222243338444555555555555"],
        ["braced", "{11111111-2222-4333-8444-555555555555}"],
        ["non-hex character", "1111111g-2222-4333-8444-555555555555"],
        ["trailing newline", "11111111-2222-4333-8444-555555555555\n"],
    ]

    const keys: Array<keyof PreviewPublicationIds> = [
        "tenantId",
        "documentId",
        "areaId",
        "publicationId",
    ]

    for (const key of keys) {
        for (const [label, value] of invalidValues) {
            it(`returns no URL when ${key} is ${label}`, () => {
                expect(buildPreviewPublicationUrl(BUCKET, {...VALID, [key]: value})).toBeNull()
            })
        }
    }

    it("produces a different URL when the publication ID changes", () => {
        const first = buildPreviewPublicationUrl(BUCKET, VALID)
        const second = buildPreviewPublicationUrl(BUCKET, {
            ...VALID,
            publicationId: "12345678-90ab-4cde-8f01-234567890abc",
        })
        expect(first).not.toBeNull()
        expect(second).not.toBeNull()
        expect(second).not.toBe(first)
        expect(second).toContain("/12345678-90ab-4cde-8f01-234567890abc.json")
    })
})
