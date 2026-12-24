// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETranslationScope, initializeLanguages} from "@sequentech/ui-core"
import * as en from "../translations/en"
import * as es from "../translations/es"
import * as cat from "../translations/cat"
import * as fr from "../translations/fr"
import * as tl from "../translations/tl"
import * as gl from "../translations/gl"
import * as nl from "../translations/nl"
import * as eu from "../translations/eu"
import {getLanguageFromURL} from "../utils/queryParams"

// Only the sections that the public ballot check shows. Reading them one by one
// lets the build leave out the texts of every other screen.
initializeLanguages(
    {
        en: {
            translations: {
                a11y: en.a11y,
                footer: en.footer,
                publicBallotLocator: en.publicBallotLocator,
            },
        },
        es: {
            translations: {
                a11y: es.a11y,
                footer: es.footer,
                publicBallotLocator: es.publicBallotLocator,
            },
        },
        cat: {
            translations: {
                a11y: cat.a11y,
                footer: cat.footer,
                publicBallotLocator: cat.publicBallotLocator,
            },
        },
        fr: {
            translations: {
                a11y: fr.a11y,
                footer: fr.footer,
                publicBallotLocator: fr.publicBallotLocator,
            },
        },
        tl: {
            translations: {
                a11y: tl.a11y,
                footer: tl.footer,
                publicBallotLocator: tl.publicBallotLocator,
            },
        },
        gl: {
            translations: {
                a11y: gl.a11y,
                footer: gl.footer,
                publicBallotLocator: gl.publicBallotLocator,
            },
        },
        nl: {
            translations: {
                a11y: nl.a11y,
                footer: nl.footer,
                publicBallotLocator: nl.publicBallotLocator,
            },
        },
        eu: {
            translations: {
                a11y: eu.a11y,
                footer: eu.footer,
                publicBallotLocator: eu.publicBallotLocator,
            },
        },
    },
    getLanguageFromURL(),
    ETranslationScope.VOTING_PORTAL
)
