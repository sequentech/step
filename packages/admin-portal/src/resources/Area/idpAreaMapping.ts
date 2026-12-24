// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Key of the lookup table, written with the names of the values it joins. */
export const keyFormat = (mapping: {sources: string[]; separator: string}): string =>
    mapping.sources.map((source) => `<${source}>`).join(mapping.separator)
