// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {StorybookConfig} from "@storybook/react-vite"
import {readFileSync, readdirSync} from "node:fs"
import {join} from "node:path"
import {fileURLToPath} from "node:url"
import config from "../../ui-essentials/.storybook/main.ts"
import postcssPresetEnv from "postcss-preset-env"
import {mergeConfig, searchForWorkspaceRoot, type Plugin} from "vite"
import {adminPreviewSchema} from "../adminPreviewSchema"

// Role stories read the default tenant groups from the Keycloak realm template.
const realmTemplates = fileURLToPath(
    new URL("../../../.devcontainer/keycloak/import", import.meta.url)
)

// Story GraphQL boundaries check operations against the portal's schema. A
// module of the story bundle provides it, so no story requests it at runtime.
const SCHEMA_MODULE = "virtual:admin-graphql-schema"
const adminGraphqlSchema = (): Plugin => ({
    name: "admin-graphql-schema",
    resolveId: (id) => (id === SCHEMA_MODULE ? `\0${SCHEMA_MODULE}` : undefined),
    load: (id) =>
        id === `\0${SCHEMA_MODULE}`
            ? `export default ${JSON.stringify(
                  readFileSync(new URL("../graphql.schema.json", import.meta.url), "utf8")
              )}`
            : undefined,
})

const CROSS_ORIGIN_ISOLATION = {
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cross-Origin-Resource-Policy": "cross-origin",
}

// Vite pre-bundles each deep MUI import separately; one first reached while
// stories run reloads the page and fails the stories in flight. Every deep MUI
// import in the portal's source is known before the run.
const sources = fileURLToPath(new URL("../src", import.meta.url))
const MUI_DEEP_IMPORT = /from "(@mui\/(?:icons-material|material)\/[A-Za-z]+)"/g
const muiDeepImports = [
    ...new Set(
        readdirSync(sources, {recursive: true, encoding: "utf8"})
            .filter((file) => /\.tsx?$/.test(file))
            .flatMap((file) =>
                [...readFileSync(join(sources, file), "utf8").matchAll(MUI_DEEP_IMPORT)].map(
                    ([, specifier]) => specifier
                )
            )
    ),
].sort()

const adminConfig = {
    ...config,
    staticDirs: ["../public"],
    // The portal's font, linked as its page links it (public/index.html). Without it
    // every story is drawn in whatever sans-serif the machine has: DejaVu Sans on Linux.
    previewHead: (head = "") => `${head}<link rel="stylesheet" href="roboto.css" />`,
    viteFinal: async (viteConfig, options) =>
        mergeConfig(await config.viteFinal!(viteConfig, options), {
            // The embed's schema module too: no story imports src/embed/index.tsx, but
            // the coverage report compiles every source file through this server, and
            // Vitest reports the failure of the next server it tries instead.
            plugins: [adminGraphqlSchema(), adminPreviewSchema()],
            // As in webpack.config.cjs: public assets such as /tinymce are served from the root.
            define: {"process.env.MAX_DIFF_LINES": "500", "process.env.PUBLIC_URL": '""'},
            server: {
                fs: {allow: [searchForWorkspaceRoot(process.cwd()), realmTemplates]},
                headers: CROSS_ORIGIN_ISOLATION,
            },
            css: {postcss: {plugins: [postcssPresetEnv()]}},
            optimizeDeps: {
                // When Vite finds a dependency while stories run, it bundles it
                // and reloads the page, failing the stories in flight. Scanning
                // every story file first finds the packages they reach.
                entries: ["src/**/*.stories.tsx"],
                include: [
                    ...muiDeepImports,
                    "ra-i18n-polyglot",
                    "jotai",
                    "sql.js",
                    "idb",
                    "ra-data-hasura",
                    "react-admin-json-view",
                    "moment-timezone",
                    "@apollo/client/link/context",
                    "react-use",
                    "uuid",
                    "react-hook-form",
                    "json-edit-react",
                    "lodash/get",
                    "react-js-cron",
                    "date-fns",
                    "@tinymce/tinymce-react",
                    "intl-tel-input/react",
                    "lodash/isEqual",
                    "diff",
                    "@emotion/react",

                    "ra-language-english",
                    "graphql",
                    "keycloak-js",
                    // No story reaches these, so the scan above misses them; they
                    // are first imported while stories run (reportWebVitals.ts's
                    // dynamic import and setupTests.ts), which reloaded the page and
                    // failed the stories in flight.
                    "web-vitals",
                    "@testing-library/jest-dom",
                ],
            },
        }),
} satisfies StorybookConfig

export default adminConfig
