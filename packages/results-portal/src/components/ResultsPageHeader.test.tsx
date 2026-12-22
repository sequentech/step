// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {describe, expect, it, jest} from "@jest/globals"
import {renderToStaticMarkup} from "react-dom/server"
import {ResultsManifest, ResultsSqliteDataset} from "@/types/results"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, values?: {date: string}) => values?.date ?? key.split(".").pop(),
    }),
}))

jest.mock("@sequentech/ui-core", () => ({toBCP47: (locale: string) => locale}))

jest.mock("@/services/resultLabels", () => ({
    translatedLabel: (row?: {name?: string}, _locale?: string, fallback?: string) =>
        row?.name ?? fallback,
}))

import {ResultsPageHeader} from "./ResultsPageHeader"

const header = (manifest: Partial<ResultsManifest>, eventName?: string, locale = "en"): string =>
    renderToStaticMarkup(
        <ResultsPageHeader
            title="Election results"
            manifest={manifest as ResultsManifest}
            dataset={
                {
                    election_event: eventName ? [{id: "event", name: eventName}] : [],
                } as unknown as ResultsSqliteDataset
            }
            locale={locale}
        />
    )

describe("ResultsPageHeader", () => {
    it("names the election event above the title of the page", () => {
        const markup = header({}, "Annual election")

        expect(markup).toMatch(/seq-results-page__event[^"]*">Annual election</)
        expect(markup.indexOf("Annual election")).toBeLessThan(markup.indexOf("Election results"))
    })

    it("tells when the results were published in the language of the page", () => {
        const published_at = "2026-11-08T12:00:00Z"

        expect(header({published_at})).toMatch(/__published[^"]*">November 8, 2026/)
        expect(header({published_at}, undefined, "es")).toMatch(
            /__published[^"]*">8 de noviembre de 2026/
        )
    })

    it("leaves out the name and the date that the results don't have", () => {
        const markup = header({})

        expect(markup).toContain("Election results")
        expect(markup).not.toContain("seq-results-page__event")
        expect(markup).not.toContain("seq-results-page__published")
    })
})
