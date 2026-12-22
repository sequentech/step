// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo} from "react"
import {CacheProvider, EmotionCache, withEmotionCache} from "@emotion/react"
import Stack, {StackProps} from "@mui/material/Stack"
import {styled} from "@mui/material/styles"
import {
    PLATFORM_BRANDING_HIDDEN_CLASS,
    PresentationCssScope,
    sanitizePresentationCss,
} from "@sequentech/ui-core"

const StyledWrapper = styled(Stack, {
    shouldForwardProp: (prop) => prop !== "customCss",
})<{customCss: string}>`
    &.${PLATFORM_BRANDING_HIDDEN_CLASS} .app-version {
        display: none;
    }

    ${({customCss}) => customCss}
`

/** The same cache, except that the page gets only what the filter leaves of each rule. */
const withFilteredRules = (
    cache: EmotionCache,
    filter: (rule: string) => string
): EmotionCache => ({
    ...cache,
    insert: (selector, serialized, sheet, shouldCache) => {
        const filteredSheet: EmotionCache["sheet"] = Object.create(sheet)
        filteredSheet.insert = (rule) => {
            const filtered = filter(rule)
            if (filtered) {
                sheet.insert(filtered)
            }
        }
        return cache.insert(selector, serialized, filteredSheet, shouldCache)
    },
})

export interface PresentationStylesProps extends StackProps {
    /** The election event's CSS, as `sanitizePresentationCss` returns it. */
    customCss: string
    /** What the CSS may load. */
    cssScope: PresentationCssScope
}

/**
 * Applies an election event's CSS to the page inside it. Emotion rewrites some
 * declarations, so its rules are filtered again on their way to the page. The
 * components inside keep the application's own cache, and with it their styles.
 */
const PresentationStyles = withEmotionCache<PresentationStylesProps>(
    ({cssScope, children, ...props}, cache) => {
        const filteredCache = useMemo(
            () => withFilteredRules(cache, (rule) => sanitizePresentationCss(rule, cssScope)),
            [cache, cssScope]
        )

        return (
            <CacheProvider value={filteredCache}>
                <StyledWrapper {...props}>
                    <CacheProvider value={cache}>{children}</CacheProvider>
                </StyledWrapper>
            </CacheProvider>
        )
    }
)

export default PresentationStyles
