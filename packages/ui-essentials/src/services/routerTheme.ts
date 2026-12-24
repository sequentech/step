// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ThemeOptions, createTheme} from "@mui/material"
import {LinkProps} from "@mui/material/Link"
import LinkBehavior from "../components/LinkBehavior/LinkBehavior"
import {adminThemeOptions, themeOptions} from "./theme"

// Links and link buttons change the route instead of loading the page again.
const routerLinks: ThemeOptions = {
    components: {
        MuiLink: {
            defaultProps: {
                component: LinkBehavior,
            } as LinkProps,
        },
        MuiButtonBase: {
            defaultProps: {
                LinkComponent: LinkBehavior,
            },
        },
    },
}

export const theme = createTheme(themeOptions, routerLinks)

export const adminTheme = createTheme(adminThemeOptions, routerLinks)
