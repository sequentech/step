// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {fileURLToPath} from "node:url"
import {defineConfig} from "vite"
import react from "@vitejs/plugin-react"
import {singleFileBuild, singleFilePage} from "./singleFile"

const source = (path: string) => fileURLToPath(new URL(path, import.meta.url))
const sourceEntry = (workspace: string) => source(`../${workspace}/src/index.tsx`)

/**
 * `yarn build:embed`: `embed.html` (`src/embed/`), the portal's screens for a publication
 * preview document sent by the framing window, as the Election Test Explorer ships them:
 * `dist/embed/embed.html`, one self-contained file that works from `file://` (see
 * `singleFile.ts`), with the sequent-core WebAssembly inside it. The portal itself is
 * built by webpack; this entry is compiled by Vite, with the workspace libraries from
 * their sources and sequent-core from its installed package.
 */
export default defineConfig({
    root: source("."),
    base: "./",
    publicDir: false,
    plugins: [react(), singleFilePage()],
    resolve: {
        dedupe: ["react", "react-dom"],
        alias: [
            {find: /^@\//, replacement: `${source("src")}/`},
            {find: /^@root\//, replacement: `${source("src")}/`},
            {find: /^@sequentech\/ui-core$/, replacement: sourceEntry("ui-core")},
            {find: /^@sequentech\/ui-essentials$/, replacement: sourceEntry("ui-essentials")},
        ],
    },
    define: {
        "process.env.PUBLIC_URL": '""',
    },
    build: singleFileBuild(source("dist/embed"), source("embed.html")),
})
