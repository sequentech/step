/** @jest-environment node */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {readFileSync, readdirSync} from "fs"
import {join, relative} from "path"
import ts from "typescript"

// The IVR emulator is drawn by the Election Architect, never by this portal.
const notPortalDom = new Set(["IvrCall.tsx"])

const sourceFiles = (directory: string): string[] =>
    readdirSync(directory, {withFileTypes: true}).flatMap((entry) => {
        if (entry.name === "__mocks__" || notPortalDom.has(entry.name)) return []
        const path = join(directory, entry.name)
        return entry.isDirectory()
            ? sourceFiles(path)
            : entry.name.endsWith(".tsx") && !/\.(test|stories)\./.test(entry.name)
              ? [path]
              : []
    })

// These render no element of their own, so there is nothing to hook.
const noOwnElement = new Set(["ThemeProvider", "Portal", "GlobalStyles"])

// These shared components forward a hook to a DOM element. Composite components
// (Question, Stepper, providers, etc.) are checked at their rendered elements.
const sharedDomComponents = [
    "Dialog",
    "BallotIdHelpDialog",
    "IconButton",
    "Icon",
    "InfoDataBox",
    "PageLimit",
    "PageBanner",
    "DecorativeIconBox",
    "VisuallyHidden",
    "WarnBox",
]
const sharedComponents = [
    "BallotHash",
    "BlankAnswer",
    "BreadCrumbSteps",
    "Candidate",
    "CandidatesList",
    "CountdownBar",
    "Dialog",
    "ExpandableText",
    "Footer",
    "Header",
    "IconButton",
    "LanguageMenu",
    "Loader",
    "ProfileMenu",
    "QRCode",
    "SelectElection",
    "Version",
    "WarnBox",
]
const files = [
    ...sourceFiles(__dirname),
    // The voter's screens are drawn by the shared ballot layouts, so the hooks a
    // client's stylesheet targets live there now.
    ...sourceFiles(join(__dirname, "../../ui-essentials/src/ballot")),
    ...sourceFiles(join(__dirname, "../../ui-essentials/src/components/ActionsRow")),
    ...sharedComponents.flatMap((name) =>
        sourceFiles(join(__dirname, "../../ui-essentials/src/components", name))
    ),
]

it.each(files.map((file) => [relative(__dirname, file), file]))(
    "%s gives every authored DOM element a CSS hook",
    (_name, file) => {
        const source = ts.createSourceFile(
            file,
            readFileSync(file, "utf8"),
            ts.ScriptTarget.Latest,
            true,
            ts.ScriptKind.TSX
        )
        const domComponents = new Set(sharedDomComponents)
        // The shared IconButton hooks its button separately from its SVG;
        // MUI components use className on their root element.
        const hookProperties = new Map([["IconButton", "buttonClassName"]])
        const collect = (node: ts.Node) => {
            if (
                ts.isImportDeclaration(node) &&
                ts.isStringLiteral(node.moduleSpecifier) &&
                /^(?:@mui\/(?:material|icons-material)(?:\/|$)|@fortawesome\/react-fontawesome$|mui-image$)/.test(
                    node.moduleSpecifier.text
                )
            ) {
                const clause = node.importClause
                if (clause?.name) {
                    domComponents.add(clause.name.text)
                    hookProperties.set(clause.name.text, "className")
                }
                if (clause?.namedBindings && ts.isNamedImports(clause.namedBindings)) {
                    clause.namedBindings.elements.forEach((item) => {
                        domComponents.add(item.name.text)
                        hookProperties.set(item.name.text, "className")
                    })
                }
            }
            if (
                ts.isVariableDeclaration(node) &&
                ts.isIdentifier(node.name) &&
                node.initializer &&
                /^styled[<(]/.test(node.initializer.getText(source))
            )
                domComponents.add(node.name.text)
            ts.forEachChild(node, collect)
        }
        collect(source)
        const missing: string[] = []
        const visit = (node: ts.Node) => {
            if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
                const tag = node.tagName.getText(source)
                const property = hookProperties.get(tag) ?? "className"
                const hasHook = node.attributes.properties.some(
                    (attribute) =>
                        ts.isJsxAttribute(attribute) &&
                        [property, "classes"].includes(attribute.name.getText(source))
                )
                // Candidate's icon compatibility wrappers forward all SVG props.
                const forwardsIconProps =
                    tag === "Icon" &&
                    node.attributes.properties.some((attribute) =>
                        ts.isJsxSpreadAttribute(attribute)
                    )
                if (
                    !noOwnElement.has(tag) &&
                    (/^[a-z]/.test(tag) || domComponents.has(tag)) &&
                    !hasHook &&
                    !forwardsIconProps
                ) {
                    missing.push(
                        `${source.getLineAndCharacterOfPosition(node.getStart()).line + 1}: ${tag}`
                    )
                }
            }
            ts.forEachChild(node, visit)
        }
        visit(source)
        expect(missing).toEqual([])
    }
)
