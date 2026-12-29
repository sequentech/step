// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EUploadFailure, EUploadStage} from "@/services/documentUpload"
import catalanTranslation from "./cat"
import englishTranslation from "./en"
import spanishTranslation from "./es"
import basqueTranslation from "./eu"
import frenchTranslation from "./fr"
import galicianTranslation from "./gl"
import dutchTranslation from "./nl"
import tagalogTranslation from "./tl"

describe("document upload translations", () => {
    it.each([
        ["cat", catalanTranslation],
        ["en", englishTranslation],
        ["es", spanishTranslation],
        ["eu", basqueTranslation],
        ["fr", frenchTranslation],
        ["gl", galicianTranslation],
        ["nl", dutchTranslation],
        ["tl", tagalogTranslation],
    ])("%s has every stage and failure", (_language, {translations}) => {
        expect(Object.keys(translations.documentUpload.stage).sort()).toEqual(
            Object.values(EUploadStage).sort()
        )
        expect(Object.keys(translations.documentUpload.error).sort()).toEqual(
            Object.values(EUploadFailure).sort()
        )
    })
})
