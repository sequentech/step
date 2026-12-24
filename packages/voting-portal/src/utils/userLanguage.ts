// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {getValueFromCookie, setCookie, USER_LANGUAGE_COOKIE_NAME} from "@sequentech/ui-core"

/** Keeps the language a person chose for the pages they open later. */
export const rememberUserLanguage = (language: string): void => {
    if (getValueFromCookie(USER_LANGUAGE_COOKIE_NAME) !== language) {
        setCookie(USER_LANGUAGE_COOKIE_NAME, language)
    }
}
