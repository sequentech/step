// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useMemo} from "react"
import {StackProps} from "@mui/material/Stack"
import {
    eventLogo as sharedEventLogo,
    hidesPlatformBranding,
    IElectionEventPresentation,
    PLATFORM_BRANDING_HIDDEN_CLASS,
    PresentationCssScope,
    sanitizePresentationCss,
} from "@sequentech/ui-core"
import {PresentationStyles} from "@sequentech/ui-essentials"
import SequentLogo from "@sequentech/ui-essentials/public/Sequent_logo.svg"
import BlankLogoImg from "@sequentech/ui-essentials/public/blank_logo.svg"
import {SettingsContext} from "../../providers/SettingsContextProvider"

type Presentation = IElectionEventPresentation | null | undefined

export const EVENT_STYLES_CLASS = "voting-portal-wrapper"

const useEventCssScope = (): PresentationCssScope => {
    const {globalSettings} = useContext(SettingsContext)

    return useMemo(
        () => ({baseUrl: document.baseURI, publicBucketUrl: globalSettings.PUBLIC_BUCKET_URL}),
        [globalSettings.PUBLIC_BUCKET_URL]
    )
}

// Every page of the portal, the error page included, sits inside this wrapper
// so the election event's CSS reaches all of them.
export const EventStyles: React.FC<StackProps & {customCss: string}> = (props) => (
    <PresentationStyles cssScope={useEventCssScope()} {...props} />
)

export const eventStylesClassName = (presentation: Presentation): string =>
    hidesPlatformBranding(presentation)
        ? `${EVENT_STYLES_CLASS} ${PLATFORM_BRANDING_HIDDEN_CLASS}`
        : EVENT_STYLES_CLASS

export const useEventCss = (presentation: Presentation): string => {
    const scope = useEventCssScope()

    return useMemo(
        () => sanitizePresentationCss(presentation?.css ?? "", scope),
        [presentation?.css, scope]
    )
}

export const eventLogo = (presentation: Presentation): string =>
    sharedEventLogo(presentation, {platform: SequentLogo, blank: BlankLogoImg})
