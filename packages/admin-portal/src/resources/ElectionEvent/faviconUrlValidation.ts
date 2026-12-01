// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {isPageIconUrl} from "@sequentech/ui-core"

// An empty field means the event sets no icon of its own.
export const isAcceptedFaviconUrl = (value?: string | null): boolean => {
    const url = value?.trim()
    return !url || isPageIconUrl(url)
}
