// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import Stack from "@mui/material/Stack"
import {styled} from "@mui/material/styles"
import {useTranslation} from "react-i18next"
import {PageBanner} from "@sequentech/ui-essentials"

export const StyledApp = styled(Stack)`
    min-height: 100vh;

    /* Visually hidden until focused, then shown for keyboard users */
    .skip-link {
        position: absolute;
        top: -40px;
        left: 0;
        background: #fff;
        color: #000;
        padding: 8px 12px;
        z-index: 1000;
        text-decoration: none;
    }
    .skip-link:focus {
        top: 0;
    }
`

export const SkipNavigation: React.FC = () => {
    const {t} = useTranslation()

    return (
        <nav className="skip-navigation" aria-label={t("a11y.skipToContent")}>
            <a className="skip-link" href="#main-content">
                {t("a11y.skipToContent")}
            </a>
        </nav>
    )
}

export const MainContent: React.FC<React.PropsWithChildren> = ({children}) => (
    <PageBanner
        marginBottom="auto"
        sx={{display: "flex", position: "relative", flex: 1}}
        className="main"
        component="main"
        id="main-content"
        tabIndex={-1}
    >
        {children}
    </PageBanner>
)
