// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {isAcceptedFaviconUrl} from "./faviconUrlValidation"

test.each([undefined, null, "", "   "])("accepts the empty value %p", (value) => {
    expect(isAcceptedFaviconUrl(value)).toBe(true)
})

test.each([
    "https://event.example/icon.png",
    " http://event.example/icon.ico ",
    "/icons/event.svg",
])("accepts the web address %p", (value) => {
    expect(isAcceptedFaviconUrl(value)).toBe(true)
})

test.each(["javascript:alert(1)", "data:image/png;base64,AAAA", "file:///etc/passwd"])(
    "rejects %p",
    (value) => {
        expect(isAcceptedFaviconUrl(value)).toBe(false)
    }
)
