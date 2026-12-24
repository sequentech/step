/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import {Button, Link, Theme, ThemeProvider} from "@mui/material"
import {adminTheme, theme} from "./routerTheme"
import routerlessTheme from "./theme"

jest.mock("../components/LinkBehavior/LinkBehavior", () => ({
    __esModule: true,
    default: ({children, href}: React.PropsWithChildren<{href: string}>) => (
        <a href={href} data-router-link>
            {children}
        </a>
    ),
}))

const renderLinks = (activeTheme: Theme) => {
    render(
        <ThemeProvider theme={activeTheme}>
            <Link href="/help">Help</Link>
            <Button href="/start">Start</Button>
        </ThemeProvider>
    )
    return [screen.getByRole("link", {name: "Help"}), screen.getByRole("link", {name: "Start"})]
}

it.each([
    {portal: "voting", activeTheme: theme},
    {portal: "admin", activeTheme: adminTheme},
])("leaves the links of the $portal portal to its router", ({activeTheme}) => {
    for (const link of renderLinks(activeTheme)) {
        expect(link).toHaveAttribute("data-router-link")
    }
})

it("shows plain links in an application without a router", () => {
    const [help, start] = renderLinks(routerlessTheme)

    expect(help).toHaveAttribute("href", "/help")
    expect(start).toHaveAttribute("href", "/start")
    expect(help).not.toHaveAttribute("data-router-link")
    expect(start).not.toHaveAttribute("data-router-link")
})

it("looks the same with and without a router", () => {
    const withoutLinks = ({components, ...options}: Theme) => ({
        ...options,
        components: {...components, MuiLink: undefined, MuiButtonBase: undefined},
    })

    expect(JSON.stringify(withoutLinks(routerlessTheme))).toBe(JSON.stringify(withoutLinks(theme)))
    expect(routerlessTheme.components?.MuiLink?.styleOverrides).toEqual(
        theme.components?.MuiLink?.styleOverrides
    )
    expect(routerlessTheme.components?.MuiButtonBase?.styleOverrides).toEqual(
        theme.components?.MuiButtonBase?.styleOverrides
    )
})
