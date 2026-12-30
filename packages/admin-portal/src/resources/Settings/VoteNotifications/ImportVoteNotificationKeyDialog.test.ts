/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen} from "@testing-library/react"
import {ImportVoteNotificationKeyDialog} from "./ImportVoteNotificationKeyDialog"

jest.mock("@apollo/client", () => ({
    gql: () => ({}),
    useMutation: () => [jest.fn(), {loading: false}],
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))

const dialog = (open: boolean) =>
    React.createElement(ImportVoteNotificationKeyDialog, {
        open,
        onClose: jest.fn(),
        onImported: jest.fn(),
    })

const privateKey = () =>
    (screen.getByLabelText(/importDialog\.privateKey/) as HTMLTextAreaElement).value

/** Chooses a file that is read only when the returned function gives its contents. */
const chooseFile = () => {
    const file = new File([], "key.pem")
    let finish: (contents: string) => void = () => undefined
    const contents = new Promise<string>((resolve) => {
        finish = resolve
    })
    file.text = () => contents
    fireEvent.change(document.querySelector('input[type="file"]') as HTMLInputElement, {
        target: {files: [file]},
    })
    return (text: string) => act(async () => finish(text))
}

it("forgets a key file that is still being read when the dialog is closed", async () => {
    const {rerender} = render(dialog(true))
    const finish = chooseFile()
    fireEvent.click(screen.getByRole("button", {name: "common.label.cancel"}))
    await finish("a private key")
    rerender(dialog(false))
    rerender(dialog(true))
    expect(privateKey()).toBe("")
})

it("keeps the key of the last file chosen, whichever is read first", async () => {
    render(dialog(true))
    const finishFirst = chooseFile()
    const finishLast = chooseFile()
    await finishLast("the last key")
    await finishFirst("the first key")
    expect(privateKey()).toBe("the last key")
})
