// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {i18n} from "@sequentech/ui-core"

const TIME = "SIGNED_CLOSE_TIME"

/** Matches a signed close text whatever the formatted time, in the story's language. */
export const signedClosePattern = (key: string, values: {code: string; signers: string}) =>
    new RegExp(
        `^${i18n
            .t(key, {...values, time: TIME})
            .replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
            .replace(TIME, ".+")}$`
    )
