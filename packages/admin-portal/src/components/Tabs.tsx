// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {SyntheticEvent} from "react"
import {styled} from "@mui/material/styles"

import {Tabs as MuiTabs, Tab as MuiTab, Box} from "@mui/material"
import {useTranslation} from "react-i18next"

const TabStyles = {
    Wrapper: styled("div")`
        display: flex;
        flex-direction: column;
        align-items: flex-start;
        width: 100%;
        border-bottom: 1px solid rgba(0, 0, 0, 0.12);

        .MuiTabs-scroller {
            margin-bottom: 10px;
        }
    `,
    Content: styled("div")`
        box-sizing: border-box;
        width: 100%;
        padding: 2rem var(--2, 16px);
    `,
}

export const Tabs: React.FC<{
    elements: Array<{
        /** Selects the tab from a link's `tabId`, whatever its position. */
        id?: string
        label: string
        component: React.ComponentType<any>
        action?: (index: number) => void
        props?: Record<string, unknown>
    }>
    selectedTab?: number
    onSelectedTabChange?: (index: number) => void
}> = ({elements, selectedTab, onSelectedTabChange, ...props}) => {
    const {t} = useTranslation()
    const baseUrl = new URL(window.location.href)
    const linkedTabId = baseUrl?.searchParams?.get("tabId")
    const linkedTab = linkedTabId ? elements.findIndex((element) => element.id === linkedTabId) : -1
    const [internalSelectedTab, setInternalSelectedTab] = React.useState(() =>
        linkedTab >= 0 ? linkedTab : Number.parseInt(baseUrl?.searchParams?.get("tabIndex") ?? "0")
    )
    // A linked tab that appears only once permissions load is still opened,
    // unless the user picked another tab meanwhile.
    const followedLink = React.useRef(!linkedTabId || linkedTab >= 0)
    const requestedTab = selectedTab ?? internalSelectedTab
    const validSelection =
        Number.isInteger(requestedTab) && requestedTab >= 0 && requestedTab < elements.length
    // Render the fallback immediately, including while a controlled parent updates.
    const activeTab = validSelection ? requestedTab : 0
    const selectedElement = elements[activeTab]

    const handleChange = (event: SyntheticEvent<Element, Event>, newValue: number) => {
        followedLink.current = true
        setInternalSelectedTab(newValue)
        onSelectedTabChange?.(newValue)
    }

    // One choice per render: the linked tab once it appears, else the first
    // tab when the selection is not one of the tabs.
    React.useEffect(() => {
        if (!followedLink.current && linkedTab >= 0) {
            followedLink.current = true
            setInternalSelectedTab(linkedTab)
            onSelectedTabChange?.(linkedTab)
        } else if (elements.length > 0 && !validSelection) {
            setInternalSelectedTab(0)
            onSelectedTabChange?.(0)
        }
    }, [linkedTab, validSelection, elements.length, onSelectedTabChange])

    const SelectedComponent = selectedElement?.component

    return (
        <TabStyles.Wrapper>
            <Box
                sx={{
                    width: "100%",
                    bgcolor: "background.paper",
                    borderBottom: 1,
                    borderColor: "divider",
                }}
            >
                <MuiTabs
                    variant="scrollable"
                    allowScrollButtonsMobile
                    scrollButtons="auto"
                    value={selectedElement ? activeTab : false}
                    onChange={handleChange}
                    indicatorColor="primary"
                    textColor="primary"
                    aria-label="disabled tabs example"
                >
                    {elements.map(
                        (tab: {label: string; action?: (index: number) => void}, index: number) => (
                            <MuiTab
                                key={tab.label}
                                label={tab.label}
                                onClick={() => tab?.action?.(index) ?? null}
                            />
                        )
                    )}
                </MuiTabs>
            </Box>
            <TabStyles.Content>
                <React.Suspense fallback={<div>{t("loading")}</div>}>
                    {SelectedComponent ? (
                        <SelectedComponent {...props} {...selectedElement?.props} />
                    ) : null}
                </React.Suspense>
            </TabStyles.Content>
        </TabStyles.Wrapper>
    )
}
