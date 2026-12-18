// SPDX-FileCopyrightText: 2024 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {SyntheticEvent} from "react"
import styled from "@emotion/styled"

import {Tabs as MuiTabs, Tab as MuiTab, Box} from "@mui/material"

const TabStyles = {
    Wrapper: styled.div`
        display: flex;
        flex-direction: column;
        align-items: left;
        border-bottom: 1px solid rgba(0, 0, 0, 0.12);

        .MuiTabs-scroller {
            margin-bottom: 10px;
        }
    `,
    Content: styled.div`
        width: 100%;
        padding: 2rem var(--2, 16px);
    `,
}

export const Tabs: React.FC<{
    elements: {
        label: string
        component: React.FC<any>
        props?: Record<string, any>
        action?: (index: number, isActive: boolean) => void
    }[]
}> = ({elements}) => {
    const baseUrl = new URL(window.location.href)
    const [selectedTab, setSelectedTab] = React.useState(
        Number.parseInt(baseUrl?.searchParams?.get("tabIndex") ?? "0")
    )

    const handleChange = (event: SyntheticEvent<Element, Event>, newValue: number) => {
        setSelectedTab(newValue)
    }

    const SelectedComponent = elements[selectedTab]?.component
    const selectedProps = elements[selectedTab]?.props ?? {}

    return (
        <TabStyles.Wrapper>
            <Box
                sx={{
                    bgcolor: "background.paper",
                    borderBottom: 1,
                    borderColor: "divider",
                }}
            >
                <MuiTabs
                    variant="scrollable"
                    allowScrollButtonsMobile
                    scrollButtons="auto"
                    value={selectedTab}
                    onChange={handleChange}
                    indicatorColor="primary"
                    textColor="primary"
                    aria-label="disabled tabs example"
                >
                    {elements.map(
                        (
                            tab: {
                                label: string
                                action?: (index: number, isActive: boolean) => void
                            },
                            index: number
                        ) => (
                            <MuiTab
                                key={tab.label}
                                label={tab.label}
                                onClick={() => tab?.action?.(index, index === selectedTab) ?? null}
                            />
                        )
                    )}
                </MuiTabs>
            </Box>

            <TabStyles.Content>
                {SelectedComponent ? <SelectedComponent {...selectedProps} /> : null}
            </TabStyles.Content>
        </TabStyles.Wrapper>
    )
}
