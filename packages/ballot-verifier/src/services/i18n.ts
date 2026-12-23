// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {ETranslationScope, initializeLanguages} from "@sequentech/ui-core"
import englishTranslation from "../translations/en"
import spanishTranslation from "../translations/es"
import catalanTranslation from "../translations/cat"
import frenchTranslation from "../translations/fr"
import tagalogTranslation from "../translations/tl"
import galegoTranslation from "../translations/gl"
import {ballotFaceTranslations} from "../translations/ballotFace"
import merge from "lodash/merge"

// The verifier's own strings win over the ballot face's, which come from the voting portal.
const withBallotFace = (lang: keyof typeof ballotFaceTranslations, own: object) =>
    merge({}, {translations: ballotFaceTranslations[lang]}, own)

export const getLanguageFromURL = () => {
    const params = new URLSearchParams(window.location.search)
    return params.get("lang") || undefined
}

initializeLanguages(
    {
        en: withBallotFace("en", englishTranslation),
        es: withBallotFace("es", spanishTranslation),
        cat: withBallotFace("cat", catalanTranslation),
        fr: withBallotFace("fr", frenchTranslation),
        tl: withBallotFace("tl", tagalogTranslation),
        gl: withBallotFace("gl", galegoTranslation),
    },
    getLanguageFromURL(),
    ETranslationScope.BALLOT_VERIFIER
)
