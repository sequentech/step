// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createRequire} from "node:module"
import {fileURLToPath} from "node:url"
import {defineConfig, type Alias} from "vite"
import react from "@vitejs/plugin-react"
import postcssPresetEnv from "postcss-preset-env"
import {singleFileBuild, singleFilePage} from "../workbench/singleFile"
import {adminPreviewSchema} from "./adminPreviewSchema"

// CommonJS, which this package (`"type": "module"`) can only require.
const {sequentCoreViteAlias} = createRequire(import.meta.url)(
    "../ui-core/sequent-core-dev.cjs"
) as {
    sequentCoreViteAlias: () => Alias[]
}

const source = (path: string) => fileURLToPath(new URL(path, import.meta.url))
const sourceEntry = (workspace: string) => source(`../${workspace}/src/index.tsx`)

/**
 * `yarn build:embed`: `embed.html` (`src/embed/`), the portal's screens for an election
 * event or a tally sent by the framing window, as the Election Test Explorer ships them:
 * `dist/embed/embed.html`, one self-contained file that works from `file://` (see
 * `../workbench/singleFile.ts`). The portal itself is built by webpack; this entry is
 * compiled by Vite as the portal's Storybook compiles its components (.storybook/main.ts).
 */
export default defineConfig({
    root: source("."),
    base: "./",
    publicDir: false,
    plugins: [react(), adminPreviewSchema(), singleFilePage()],
    resolve: {
        dedupe: ["react", "react-dom"],
        alias: [
            {find: /^@\//, replacement: `${source("src")}/`},
            {find: /^@root\//, replacement: `${source("src")}/`},
            {find: /^@sequentech\/ui-core$/, replacement: sourceEntry("ui-core")},
            {find: /^@sequentech\/ui-essentials$/, replacement: sourceEntry("ui-essentials")},
            ...sequentCoreViteAlias(),
        ],
    },
    // As the Storybook configures it: postcss.config.cjs is webpack's.
    css: {postcss: {plugins: [postcssPresetEnv()]}},
    // As webpack.config.cjs defines them for the portal.
    define: {
        "process.env.PUBLIC_URL": '""',
        "process.env.MAX_DIFF_LINES": "500",
        "process.env.SECONDS_TO_SHOW_COUNTDOWN": "undefined",
        "process.env.SECONDS_TO_SHOW_ALERT": "undefined",
    },
    build: singleFileBuild(source("dist/embed"), source("embed.html")),
})
