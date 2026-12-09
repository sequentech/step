// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {matchPath, matchRoutes, resolvePath} from "react-router"

// A pathname with a long run of slashes used to take quadratic time to match
// (CVE-2026-139998), freezing the tab that opened such a link. Fixed versions
// handle these in a few milliseconds; vulnerable ones take seconds.
const CRAFTED_SLASHES = "/".repeat(40000)
const MAX_MATCH_MS = 250

function elapsedMs(run: () => unknown): number {
    const start = performance.now()
    run()
    return performance.now() - start
}

describe("route matching on crafted pathnames", () => {
    it("matches a catch-all route quickly", () => {
        expect(elapsedMs(() => matchPath({path: "*"}, `${CRAFTED_SLASHES}x`))).toBeLessThan(
            MAX_MATCH_MS
        )
    })

    it("matches a splat route quickly", () => {
        expect(
            elapsedMs(() => matchPath({path: "/settings/*"}, `/settings${CRAFTED_SLASHES}x`))
        ).toBeLessThan(MAX_MATCH_MS)
    })

    it("matches nested routes quickly", () => {
        const routes = [{path: "/", children: [{path: "settings/*"}, {path: "*"}]}]
        expect(elapsedMs(() => matchRoutes(routes, `${CRAFTED_SLASHES}x`))).toBeLessThan(
            MAX_MATCH_MS
        )
    })

    it("resolves a relative path quickly", () => {
        expect(elapsedMs(() => resolvePath("x", `${CRAFTED_SLASHES}x`))).toBeLessThan(MAX_MATCH_MS)
    })
})

describe("route matching trailing slashes", () => {
    it("strips trailing slashes from the matched base", () => {
        expect(matchPath({path: "/settings/*"}, "/settings///")?.pathnameBase).toBe("/settings")
        expect(matchPath({path: "/settings"}, "/settings///")?.pathnameBase).toBe("/settings")
        expect(matchPath({path: "/"}, "///")?.pathnameBase).toBe("/")
    })

    it("keeps the splat value and nested bases", () => {
        expect(matchPath({path: "/settings/*"}, "/settings/a/b//")?.params["*"]).toBe("a/b//")
        const matches = matchRoutes(
            [{path: "/", children: [{path: "settings", children: [{path: "*"}]}]}],
            "/settings/a//"
        )
        expect(matches?.map((match) => match.pathnameBase)).toEqual(["/", "/settings", "/settings"])
    })

    it("resolves relative paths against a base with trailing slashes", () => {
        expect(resolvePath("x", "/a///").pathname).toBe("/a/x")
        expect(resolvePath("..", "/a/b//").pathname).toBe("/a")
        expect(resolvePath("x", "///").pathname).toBe("/x")
    })
})
