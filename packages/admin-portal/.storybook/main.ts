// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from "fs"
import path from "path"
import type {StorybookConfig} from "@storybook/react-vite"
import postcssPresetEnv from "postcss-preset-env"
import {mergeConfig} from "vite"

// The portal's own page declares its fonts: without them every story uses another one
const fontFaces = readFileSync(path.resolve(__dirname, "../public/index.html"), "utf8")
    .match(/@font-face \{[^}]*\}/g)
    ?.join("\n")
    .replaceAll("%PUBLIC_URL%/", "")

const uiEssentials = path.resolve(__dirname, "../../ui-essentials/src")

const config: StorybookConfig = {
    stories: ["../src/**/*.stories.tsx"],
    framework: {name: "@storybook/react-vite", options: {}},
    staticDirs: ["../public"],
    previewHead: (head) => `${head}<style>${fontFaces}</style>`,
    viteFinal: (viteConfig) =>
        mergeConfig(viteConfig, {
            resolve: {
                alias: [
                    {find: /^@(?=\/)/, replacement: path.resolve(__dirname, "../src")},
                    // Vite can't read the copy of MUI inside the built library
                    {
                        find: /^@sequentech\/ui-essentials$/,
                        replacement: `${uiEssentials}/index.tsx`,
                    },
                    {find: "@root", replacement: uiEssentials},
                ],
            },
            // As in webpack.config.cjs
            define: {"process.env.MAX_DIFF_LINES": "500", "process.env.PUBLIC_URL": '""'},
            css: {postcss: {plugins: [postcssPresetEnv()]}},
            optimizeDeps: {
                // Vite reloads the page when it finds a dependency while a story runs
                entries: ["src/**/*.stories.tsx"],
                exclude: ["sequent-core"],
            },
        }),
}

export default config
