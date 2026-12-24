// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import type {OutputAsset, OutputChunk} from "rollup"
import type {Plugin, UserConfig} from "vite"

/**
 * Builds a page as one self-contained HTML file: what the Election Test Explorer ships as
 * an embed of its report, which is opened from `file://` once unzipped. There, Chrome and
 * Firefox load neither ES modules nor `fetch` from other files, so every script is one
 * classic inline script, every stylesheet an inline `<style>`, and every asset (fonts,
 * images, WebAssembly) a `data:` URL inside them.
 *
 * `build` is the part of the Vite configuration this needs: one entry, an IIFE with its
 * dynamic imports inlined, and assets always inlined. A page that imports modules
 * dynamically therefore gets them all at once.
 */
export const singleFileBuild = (outDir: string, page: string): UserConfig["build"] => ({
    outDir,
    emptyOutDir: true,
    sourcemap: false,
    // Every asset becomes a `data:` URL, the WebAssembly included.
    assetsInlineLimit: () => true,
    cssCodeSplit: false,
    modulePreload: false,
    chunkSizeWarningLimit: 64_000,
    reportCompressedSize: false,
    rollupOptions: {
        input: {embed: page},
        output: {format: "iife", inlineDynamicImports: true},
    },
})

/** `</script` and `<!--` would end or confuse the inline script; JavaScript reads both escaped. */
const inlineScript = (code: string) =>
    code.replace(/<\/(script)/gi, "<\\/$1").replace(/<!--/g, "<\\!--")

const inlineStyle = (code: string) => code.replace(/<\/(style)/gi, "<\\/$1")

/**
 * Moves the bundle's script and stylesheets into the HTML page and drops them from the
 * output, so the page is the only file. The script goes at the end of the body, where a
 * classic script sees the whole document, as a deferred module would.
 */
export function singleFilePage(): Plugin {
    return {
        name: "single-file-page",
        apply: "build",
        enforce: "post",
        generateBundle(_options, bundle) {
            const pages = Object.values(bundle).filter(
                (file): file is OutputAsset =>
                    file.type === "asset" && file.fileName.endsWith(".html")
            )
            for (const page of pages) {
                let html = String(page.source)
                const styles: string[] = []
                html = html.replace(
                    /<link\b[^>]*\brel="stylesheet"[^>]*\bhref="\.?\/?([^"]+)"[^>]*>/g,
                    (tag, name: string) => {
                        const css = bundle[name]
                        if (!css || css.type !== "asset") return tag
                        styles.push(inlineStyle(String(css.source)))
                        delete bundle[name]
                        return ""
                    }
                )
                const scripts: string[] = []
                html = html.replace(
                    /<script\b[^>]*\bsrc="\.?\/?([^"]+)"[^>]*><\/script>/g,
                    (tag, name: string) => {
                        const chunk = bundle[name]
                        if (!chunk || chunk.type !== "chunk") return tag
                        scripts.push(inlineScript((chunk as OutputChunk).code))
                        delete bundle[name]
                        return ""
                    }
                )
                if (/<script\b[^>]*\bsrc=|<link\b[^>]*\bstylesheet/.test(html))
                    this.error(`${page.fileName} still loads a file after inlining`)
                // Replaced by functions: a string replacement would read `$'` and `$&` in
                // the code as patterns.
                html = html.replace(
                    "</head>",
                    () => `${styles.map((css) => `<style>${css}</style>`).join("")}</head>`
                )
                html = html.replace(
                    "</body>",
                    () => `${scripts.map((code) => `<script>${code}</script>`).join("")}</body>`
                )
                page.source = html
            }
            const left = Object.keys(bundle).filter((name) => !name.endsWith(".html"))
            if (left.length) this.error(`Files left beside the page: ${left.join(", ")}`)
        },
    }
}
