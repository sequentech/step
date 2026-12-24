/**
 * @jest-environment jsdom
 * @jest-environment-options {"url": "http://127.0.0.1:3000/"}
 */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {getValueFromCookie, setCookie} from "./cookies"

it("works on an IP address", () => {
    setCookie("LANGUAGE", "es")

    expect(getValueFromCookie("LANGUAGE")).toBe("es")
    expect(document.cookie).toBe("LANGUAGE=es")
})
