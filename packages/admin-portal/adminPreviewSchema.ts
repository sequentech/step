// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from "node:fs"
import type {Plugin} from "vite"

const SCHEMA_MODULE = "virtual:admin-preview-schema"

/** Drops every `description` of an introspection, which the embed's schema does not need. */
const withoutDescriptions = (_key: string, value: unknown) =>
    value && typeof value === "object" && !Array.isArray(value) && "description" in value
        ? {...value, description: null}
        : value

/**
 * `virtual:admin-preview-schema`, which the embed (`src/embed/index.tsx`) imports: the
 * portal's GraphQL schema (graphql.schema.json, what the code generator and the
 * Storybook's boundaries use) as one minified string without descriptions. The embed
 * answers queries through it, and the file is more than twice as large as written.
 *
 * Every Vite server that compiles `src/` provides it: the embed build
 * (vite.embed.config.ts) and the Storybook (.storybook/main.ts), whose Vitest run
 * compiles each source file no story imports for its coverage report.
 */
export const adminPreviewSchema = (): Plugin => ({
    name: "admin-preview-schema",
    resolveId: (id) => (id === SCHEMA_MODULE ? `\0${SCHEMA_MODULE}` : undefined),
    load: (id) =>
        id === `\0${SCHEMA_MODULE}`
            ? `export default ${JSON.stringify(
                  JSON.stringify(
                      JSON.parse(
                          readFileSync(new URL("graphql.schema.json", import.meta.url), "utf8")
                      ),
                      withoutDescriptions
                  )
              )}`
            : undefined,
})
