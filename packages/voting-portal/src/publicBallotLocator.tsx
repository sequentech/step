// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import ReactDOM from "react-dom/client"
import {ThemeProvider} from "@mui/material"
import {routerlessTheme} from "@sequentech/ui-essentials"
import "./index.css"
import "./services/publicBallotLocatorI18n"
import {SettingsWrapper} from "./providers/SettingsContextProvider"
import PublicBallotLocatorApp from "./PublicBallotLocatorApp"
import {parsePublicBallotLocatorPath} from "./utils/ballotTrackerUrl"

const params = parsePublicBallotLocatorPath(window.location.pathname)

if (params) {
    const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement)
    root.render(
        <React.StrictMode>
            <SettingsWrapper>
                <ThemeProvider theme={routerlessTheme}>
                    <PublicBallotLocatorApp {...params} />
                </ThemeProvider>
            </SettingsWrapper>
        </React.StrictMode>
    )
} else {
    // The web server sends only the locator's addresses here.
    window.location.replace("/")
}
