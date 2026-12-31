// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Jest converts the modules to CommonJS, which has no import.meta. */
module.exports = ({template}) => ({
    visitor: {
        MetaProperty(path) {
            path.replaceWith(template.expression.ast(`({url: "file://" + __filename})`))
        },
    },
})
