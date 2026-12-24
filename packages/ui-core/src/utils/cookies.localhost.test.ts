/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {getValueFromCookie, setCookie} from "./cookies"

it("keeps the cookie to the host when it has no domain to share it with", () => {
    const write = jest.spyOn(document, "cookie", "set")

    setCookie("LANGUAGE", "es")

    expect(write).toHaveBeenLastCalledWith("LANGUAGE=es; Path=/; SameSite=Lax")
    expect(getValueFromCookie("LANGUAGE")).toBe("es")
})
