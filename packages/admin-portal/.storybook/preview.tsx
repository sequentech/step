// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect} from "react"
import type {Decorator, Preview} from "@storybook/react"
import {useTranslation} from "react-i18next"
import {getAllLangs} from "../src/services/i18n"
import "../src/index.css"

const Language: Decorator = (Story, {globals}) => {
    const {i18n} = useTranslation()

    useEffect(() => {
        i18n.changeLanguage(globals.locale)
    }, [globals.locale, i18n])

    return <Story />
}

const preview: Preview = {
    decorators: [Language],
    globalTypes: {
        locale: {
            name: "Locale",
            description: "Language of the portal",
            toolbar: {icon: "globe", items: getAllLangs(), showName: true},
        },
    },
    initialGlobals: {locale: "en"},
}

export default preview
