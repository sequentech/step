// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {sanitizePresentationCss} from "./sanitizePresentationCss"

const scope = {
    baseUrl: "https://vote.example.org/tenant/t1/event/e1/election-chooser",
    publicBucketUrl: "https://files.example.org/public/",
}

const sanitize = (css: string): string => sanitizePresentationCss(css, scope)

describe("sanitizePresentationCss", () => {
    it("keeps ordinary styling, nested rules and media queries", () => {
        const css = [
            "color: rgb(1, 2, 3);",
            ".candidate-item { border: 1px solid red; &:hover { color: blue; } }",
            "@media (max-width: 600px) { .header { display: none; } }",
            "@keyframes pulse { from { opacity: 0; } to { opacity: 1; } }",
        ].join("\n")

        expect(sanitize(css)).toBe(css)
    })

    it("returns an empty string for empty input", () => {
        expect(sanitize("")).toBe("")
    })

    it.each([
        ["a path on the portal origin", "url(/assets/bg.png)", "/assets/bg.png"],
        ["a relative path", "url('images/bg.png')", "images/bg.png"],
        [
            "the public bucket",
            'url("https://files.example.org/public/tenant-t1/bg.png")',
            "https://files.example.org/public/tenant-t1/bg.png",
        ],
        ["a data URI", "url(data:image/png;base64,AAAA)", "data:image/png;base64,AAAA"],
    ])("keeps background images from %s", (_name, value, url) => {
        const out = sanitize(`.banner { background-image: ${value}; color: red; }`)

        expect(out).toContain(`background-image: url("${url}")`)
        expect(out).toContain("color: red")
    })

    it.each([
        ["an absolute URL", "url(https://elsewhere.example/a.png)"],
        ["a protocol-relative URL", 'url("//elsewhere.example/a.png")'],
        ["an upper-case function name", "URL('https://elsewhere.example/a.png')"],
        ["a slash-backslash path", "url(/\\elsewhere.example/a.png)"],
        ["an escaped function name", "u\\72l(https://elsewhere.example/a.png)"],
        ["a function name split by a comment", "ur/**/l(https://elsewhere.example/a.png)"],
        ["a function name split by a line break", "ur//\nl(https://elsewhere.example/a.png)"],
        ["user info before the host", "url(https://vote.example.org@elsewhere.example/a.png)"],
        ["another port on the portal host", "url(https://vote.example.org:8443/a.png)"],
        ["a sibling of the public bucket", "url(https://files.example.org/public-x/a.png)"],
        ["another path on the bucket host", "url(https://files.example.org/other/a.png)"],
        ["an image set", 'image-set("https://elsewhere.example/a.png" 1x)'],
        ["a prefixed image set", '-webkit-image-set("https://elsewhere.example/a.png" 1x)'],
        ["a src function", 'src("https://elsewhere.example/a.png")'],
        ["a form feed before the parenthesis", 'url\f("https://elsewhere.example/a.png") &'],
        [
            "a null character inside a string",
            '"\0" "{} .d{background:url(https://elsewhere.example/a.png)} .e{"',
        ],
        [
            "text that grows in lower case",
            `${"\u0130".repeat(40)} url(https://elsewhere.example/a.png)`,
        ],
    ])("drops background images loaded through %s", (_name, value) => {
        const out = sanitize(
            `.candidate-item:has(.candidate-input:checked) { color: red; background: ${value}; }`
        )

        expect(out).not.toContain("a.png")
        expect(out).toContain(".candidate-item:has(.candidate-input:checked)")
        expect(out).toContain("color: red")
    })

    it("drops imported stylesheets and font faces", () => {
        const out = sanitize(
            [
                "@import url(https://elsewhere.example/a.css);",
                '@import "https://elsewhere.example/b.css";',
                "@IMPORT 'https://elsewhere.example/c.css';",
                "@font-face { font-family: Custom; src: url(/fonts/custom.woff2); }",
                ".title { color: red; }",
            ].join("\n")
        )

        expect(out).not.toMatch(/@import|@font-face|elsewhere|custom\.woff2/i)
        expect(out).toContain(".title { color: red; }")
    })

    it("drops generated text and keeps empty decorative content", () => {
        const out = sanitize(
            [
                '.candidate-item:nth-of-type(2) .candidate-title::after { content: "Other"; color: red; }',
                ".candidate-item:nth-of-type(3) .candidate-title::after { content: 'Other'; }",
                '.candidate-item:nth-of-type(4) { --label: "Other"; }',
                ".candidate-item:nth-of-type(4)::before { content: var(--label); }",
                '.candidate-item:nth-of-type(5) { display: list-item; list-style-type: "Other"; }',
                '.candidate-title { text-overflow: "Other"; }',
                '.divider::before { content: ""; display: block; }',
            ].join("\n")
        )

        expect(out).not.toMatch(/content: ["']Other|content: var|list-style-type|text-overflow/)
        expect(out).toContain('content: ""; display: block;')
        expect(out).toContain("color: red")
        expect(out).toContain("display: list-item")
    })

    it.each([
        "content: counter(n, lower-alpha)",
        "content: COUNTER(n)",
        "content: counters(n, x)",
        "content: attr(class)",
        "content: ATTR(class)",
    ])("drops text generated without quotes: %s", (declaration) => {
        expect(sanitize(`.a::after { color: red; ${declaration}; }`)).toBe(
            ".a::after { color: red; }"
        )
    })

    it.each([
        "--a.b::after{}content:'Other'",
        "--a.b: :after{}content:'Other'",
        "--a[b]: c{}content:'Other'",
        "--a&b: c{}content:'Other'",
        "--a\u00d7: c{}content:'Other'",
        "--: c{}content:'Other'",
    ])("drops text that follows an unreadable property name: %s", (css) => {
        const out = sanitize(`.a::after { color: red; ${css} }`)

        expect(out).toContain("color: red")
        expect(out).not.toContain("Other")
    })

    describe.each([
        ["a line separator", "(a\u2028b)"],
        ["a paragraph separator", "(a\u2029b)"],
        ["a bracket that is not closed", "(a[b)"],
    ])("text with %s", (_name, text) => {
        it("is dropped as a value", () => {
            expect(sanitize(`.a { color: red; --x: ${text}; }`)).toBe(".a { color: red; }")
        })

        it("is dropped as a selector, with its rule", () => {
            expect(sanitize(`.a:is${text} { color: blue; }.b { color: red; }`)).toBe(
                ".b { color: red; }"
            )
        })

        it("is dropped as a condition, with its at-rule", () => {
            expect(sanitize(`@media ${text} { .a { color: blue; } }.b { color: red; }`)).toBe(
                ".b { color: red; }"
            )
        })
    })

    it("drops a value that is a block", () => {
        expect(sanitize(".a { color: red; --x: {color: blue}; }")).toBe(".a { color: red; }")
    })

    it("drops rules behind an HTML comment mark", () => {
        expect(sanitize(".a { color: red; }<!-- .b { color: blue; }--> .c { color: blue; }")).toBe(
            ".a { color: red; }"
        )
    })

    it("leaves nothing of a dropped declaration in front of the next rule", () => {
        expect(sanitize(':"b" color: blue;.a { color: red; }')).toBe(".a { color: red; }")
    })

    it("keeps custom properties and vendor prefixes", () => {
        const css =
            ".a { --brand-color: red; --Space_2: 4px; --1: 0; -webkit-user-select: none; color: var(--brand-color); }"

        expect(sanitize(css)).toBe(css)
    })

    it("drops declarations with escapes or comments inside strings", () => {
        const out = sanitize(
            '.a { color: red; font-family: "x\\" y"; grid-template-areas: "/* a */"; }'
        )

        expect(out).toBe(".a { color: red; }")
    })

    it("drops text that would change the generated class name", () => {
        expect(sanitize('.a { color: red; font-family: "label:x}y;"; }')).toBe(".a { color: red; }")
        expect(sanitize(".a { --tab-label: 12px; }")).toBe(".a { --tab-label: 12px; }")
        expect(sanitize(".a{x:label:y}@layer;")).toBe("")
    })

    it.each([
        ".a /* note */ { color: red; }",
        "@media /* note */ (min-width: 1px) { .a { color: red; } }",
        "@media (min-width: 1px) /* note */ { .a { color: red; } }",
    ])("keeps the stylesheet when a comment comes before a block: %s", (css) => {
        const out = sanitize(css)

        expect(out).toContain("color: red")
        expect(out).not.toContain("note")
    })

    it.each([
        "content: url(/name.svg)",
        "content: url(data:image/svg+xml,x)",
        "list-style: url(/name.svg)",
        "list-style-image: url(/name.svg)",
        "list-style-image: url(data:image/svg+xml,x)",
    ])("drops generated images written without quotes: %s", (declaration) => {
        expect(sanitize(`.a { color: red; ${declaration}; }`)).toBe(".a { color: red; }")
    })

    it.each([
        "list-style-type: upper-alpha",
        "list-style-type: LOWER-ALPHA",
        "list-style-type: lower-greek",
        "list-style: inside upper-latin",
        "-webkit-list-style-type: upper-alpha",
    ])("drops list markers that can spell words: %s", (declaration) => {
        expect(sanitize(`.a { color: red; ${declaration}; }`)).toBe(".a { color: red; }")
    })

    it.each([
        "list-style: none",
        "list-style-type: disc",
        "list-style: square inside",
        "list-style-image: none",
    ])("keeps list markers that show no letters: %s", (declaration) => {
        expect(sanitize(`.a { ${declaration}; }`)).toContain(declaration)
    })

    it("keeps an empty url()", () => {
        expect(sanitize(".a { background: url(); }")).toContain('url("")')
    })

    it("handles a url() with a long run of spaces in linear time", () => {
        const start = Date.now()

        sanitize(`.a { background: url(${" ".repeat(60000)}()); }`)

        expect(Date.now() - start).toBeLessThan(1000)
    })

    it("returns an empty string when the stylesheet cannot be parsed", () => {
        expect(sanitize("} body { background: url(https://elsewhere.example/a.png) } .a {")).toBe(
            ""
        )
        expect(sanitize('.a { font-family: "unterminated; }')).toBe("")
    })

    it("drops declarations whose string spans lines or whose url() is malformed", () => {
        expect(sanitize('.a { color: red; font-family: "x\ny"; }')).toBe(".a { color: red; }")
        expect(sanitize(".a { color: red; background: url(/a.png b); }")).toBe(".a { color: red; }")
    })

    it("drops rules whose selector loads a resource", () => {
        expect(
            sanitize(".a { color: red; } .b[x=url(https://elsewhere.example/a)] { color: blue; }")
        ).toBe(".a { color: red; }")
    })

    it("drops declarations whose property name is not plain", () => {
        expect(sanitize(".a { color: red; x//y: blue; }")).toBe(".a { color: red; }")
    })

    it("drops every url() when the page base URL is not valid", () => {
        const out = sanitizePresentationCss(".a { color: red; background: url(/a.png); }", {
            baseUrl: "not a url",
        })

        expect(out).toBe(".a { color: red; }")
    })

    it("removes comments", () => {
        expect(sanitize("/* note */ .a { color: red; /* inner */ }")).toBe(".a { color: red; }")
    })

    it("accepts a public bucket URL without a trailing slash", () => {
        const out = sanitizePresentationCss(
            ".a { background: url(https://files.example.org/public/bg.png); }",
            {
                baseUrl: scope.baseUrl,
                publicBucketUrl: "https://files.example.org/public",
            }
        )

        expect(out).toContain("https://files.example.org/public/bg.png")
    })

    it("only accepts the page origin when there is no public bucket", () => {
        const out = sanitizePresentationCss(
            ".a { background: url(https://files.example.org/public/bg.png); }",
            {
                baseUrl: scope.baseUrl,
            }
        )

        expect(out).toBe(".a { }")
    })

    it("returns an empty string when an at-rule would change the generated class name", () => {
        expect(sanitize("@layer label:b.c; .a { color: red; }")).toBe("")
    })
})
