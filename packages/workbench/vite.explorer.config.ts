// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {fileURLToPath} from "node:url"
import {defineConfig, type UserConfig} from "vite"
import workbenchConfig from "./vite.config"
import {singleFileBuild, singleFilePage} from "./singleFile"

/**
 * `yarn build:explorer`: `embed.html` as the Election Test Explorer ships it,
 * `dist/explorer/embed.html`, one file with the voter preview's script, styles and the
 * sequent-core WebAssembly inside it, so a report opened from `file://` can frame it.
 * The same entry and providers as the `embed.html` of `yarn build`, which the Election
 * Architect frames; only the packaging differs (see `singleFile.ts`).
 */
export default defineConfig((env) => {
    const base = (
        typeof workbenchConfig === "function" ? workbenchConfig(env) : workbenchConfig
    ) as UserConfig
    return {
        ...base,
        // The Architect's wording keys are written by `yarn build`; one page here.
        plugins: [
            ...(base.plugins ?? []).filter(
                (plugin) =>
                    !(plugin && "name" in plugin && plugin.name === "workbench-voter-wording")
            ),
            singleFilePage(),
        ],
        build: singleFileBuild(
            fileURLToPath(new URL("dist/explorer", import.meta.url)),
            fileURLToPath(new URL("embed.html", import.meta.url))
        ),
    }
})
