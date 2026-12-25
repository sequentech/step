// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {playwright} from "@vitest/browser-playwright"
import {defineConfig} from "vitest/config"

/** What a page of Ironkeep allows. Tests need more for scripts, so those are left out here. */
const POLICY = [
    "style-src-attr 'none'",
    "img-src 'self' data: https:",
    "require-trusted-types-for 'script'",
].join("; ")

export default defineConfig({
    // The code of the camera is in the package of the theme for Keycloak.
    server: {fs: {allow: ["../.."]}},
    define: {POLICY: JSON.stringify(POLICY)},
    test: {
        include: ["src/**/*.test.ts"],
        restoreMocks: true,
        browser: {
            enabled: true,
            headless: true,
            screenshotFailures: false,
            provider: playwright({
                launchOptions: {
                    // A camera that shows a moving pattern, and nobody asks whether it may.
                    args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"],
                },
            }),
            instances: [{browser: "chromium"}],
        },
    },
})
