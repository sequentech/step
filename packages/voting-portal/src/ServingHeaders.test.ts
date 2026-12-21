/** @jest-environment node */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {readFileSync} from "fs"
import {join} from "path"

const packages = join(__dirname, "..", "..")
const DIRECTIVE = 'add_header Permissions-Policy "display-capture=()" always;'

/** The `RUN if [ "$SPA_NAME" = "<name>" ]` block of the image's runtime stage, if any. */
const spaBlock = (dockerfile: string, spa: string): string | undefined =>
    dockerfile
        .split(/\n(?=RUN |COPY |ARG |FROM |EXPOSE |ENTRYPOINT )/)
        .find((instruction) => instruction.includes(`"$SPA_NAME" = "${spa}"`))

/** The nginx configuration the image serves a SPA with: `default.conf` after the block's `sed`. */
const servedConfig = (spa: string): string => {
    const dockerfile = readFileSync(join(packages, "Dockerfile.prod"), "utf8")
    const conf = readFileSync(join(packages, "default.conf"), "utf8")
    const block = spaBlock(dockerfile, spa)
    const appended = block?.match(/sed -i '\/index {2}index\.html;\/a\\(.*?)' /)?.[1]
    if (!appended) {
        return conf
    }
    const lines = appended.split("\\n").join("\n")
    return conf.replace(/^(\s*index {2}index\.html;)$/m, `$1\n${lines}`)
}

describe("the voting portal's documents deny the Screen Capture API", () => {
    it("in the production image's nginx server block, which every location inherits", () => {
        const conf = servedConfig("voting-portal")
        const server = conf.slice(conf.indexOf("server {"))
        const directive = server.indexOf(DIRECTIVE)

        expect(directive).toBeGreaterThan(-1)
        expect(directive).toBeLessThan(server.indexOf("location /"))
        // A location with its own add_header would stop inheriting the server's.
        const locations = server.split(/\n\s*location /).slice(1)
        locations.forEach((location) => {
            expect(location.split("}")[0]).not.toMatch(/add_header/)
        })
    })

    it("and only the display capture, so the camera and microphone keep their defaults", () => {
        const conf = servedConfig("voting-portal")
        const policies = conf.match(/add_header Permissions-Policy "([^"]*)"/g) ?? []

        expect(policies).toEqual(['add_header Permissions-Policy "display-capture=()"'])
    })

    it("which the other portals built from the same image don't get", () => {
        for (const spa of ["admin-portal", "ballot-verifier", "results-portal"]) {
            expect(servedConfig(spa)).not.toContain("Permissions-Policy")
        }
    })

    it("from the development server too", () => {
        const config = require(join(__dirname, "..", "webpack.config.cjs")) as (
            env: Record<string, unknown>,
            argv: {mode: string}
        ) => {devServer?: {headers?: Record<string, string>}}
        const resolved = typeof config === "function" ? config({}, {mode: "development"}) : config

        expect(resolved.devServer?.headers?.["Permissions-Policy"]).toBe("display-capture=()")
    })
})
