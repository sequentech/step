// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {readFile} from "node:fs/promises"
import {fileURLToPath} from "node:url"
import {build} from "vite"

/**
 * Every element is one file that needs no other, because the server's modules embed them one by
 * one.
 */
const ELEMENTS = [
    "otp-input",
    "document-capture",
    "phone-input",
    "accessibility",
    "recaptcha",
    "language",
]

const BANNER = `/*! SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
 *  SPDX-License-Identifier: AGPL-3.0-only
 *  Built from packages/ironkeep-extensions/web: see the README there. */`

const path = (name: string) => fileURLToPath(new URL(name, import.meta.url))
/** Says whether the files are those that the sources make, and changes nothing. */
const check = process.argv.includes("--check")

let old = false
for (const name of ELEMENTS) {
    const outputs = await build({
        root: path("."),
        configFile: false,
        logLevel: "warn",
        build: {
            target: "es2022",
            write: !check,
            outDir: "dist",
            emptyOutDir: false,
            minify: true,
            lib: {entry: path(`src/${name}.ts`), formats: ["es"], fileName: () => `${name}.js`},
            rollupOptions: {output: {banner: BANNER}},
        },
    })
    if (!check) continue
    const [output] = Array.isArray(outputs) ? outputs : [outputs]
    const [file] = output !== undefined && "output" in output ? output.output : []
    const made = file?.type === "chunk" ? file.code : undefined
    if (made !== (await readFile(path(`dist/${name}.js`), "utf8").catch(() => ""))) {
        console.error(`dist/${name}.js is not what the sources make`)
        old = true
    }
}
process.exitCode = old ? 1 : 0
