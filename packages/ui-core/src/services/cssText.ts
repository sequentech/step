// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const COMPLETE_STRING = /"[^"]*"|'[^']*'/g
const STRUCTURE = /[()[\]{};]/g
const CLOSING_BRACKETS: Readonly<Record<string, string>> = {"(": ")", "[": "]", "{": "}"}
const BLOCK_START = "{"
const DECLARATION_END = ";"

/**
 * Whether a selector, a condition or a value ends where its text ends: every bracket
 * is closed by its pair, and outside brackets nothing opens a block or ends the
 * declaration. Strings don't count; they must be complete and have no escapes.
 */
export const isSelfContainedCss = (text: string): boolean => {
    const missing: string[] = []
    for (const char of text.replace(COMPLETE_STRING, "").match(STRUCTURE) ?? []) {
        if (missing.length === 0 && (char === BLOCK_START || char === DECLARATION_END)) {
            return false
        }
        if (char in CLOSING_BRACKETS) {
            missing.push(CLOSING_BRACKETS[char])
        } else if (char !== DECLARATION_END && missing.pop() !== char) {
            return false
        }
    }
    return missing.length === 0
}
