// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {createKcPageStory} from "../KcPageStory"
import {expectStickyActions} from "../scanovate/stickyActions"
import {atViewport} from "../../../../test-support/storybook/viewport"

const {KcPageStory} = createKcPageStory({pageId: "login-otp.ftl"})

const meta = {
    title: "Keycloak/Login OTP",
    component: KcPageStory,
} satisfies Meta<typeof KcPageStory>

export default meta

type Story = StoryObj<typeof meta>

const INSTRUCTION = "Open the authenticator app on your phone and enter the code it shows."
const ONE_APP = {otpLogin: {userOtpCredentials: [{id: "credential-1", userLabel: "Phone"}]}}

/** One app: the code and the button, on a phone. */
export const Default: Story = {
    ...atViewport(390),
    args: {kcContext: {...ONE_APP, url: {loginAction: "/synthetic/login-action"}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const heading = await canvas.findByRole("heading", {level: 1})
        await expect(heading).toHaveTextContent("Enter the code from your authenticator app")
        await expect(canvas.getByText(INSTRUCTION)).toBeVisible()
        const code = canvas.getByLabelText("Code from the app")
        await expect(code).toHaveAttribute("id", "otp")
        await expect(code).toHaveAttribute("name", "otp")
        await expect(code).toHaveAttribute("autocomplete", "one-time-code")
        await expect(code).toHaveAttribute("inputmode", "numeric")
        await expect(code).toBeRequired()
        await expect(code).toHaveFocus()
        await expect(code).toHaveAccessibleDescription(INSTRUCTION)
        await userEvent.type(code, "65 43a21")
        await expect(code).toHaveValue("654321")
        await expect(canvas.queryByRole("radio")).toBeNull()
        await expect(canvas.queryByRole("button", {name: "Try another way"})).toBeNull()

        const submit = canvas.getByRole("button", {name: "Submit"})
        await expect(submit).toHaveAttribute("id", "kc-login")
        await expect(submit).toHaveAttribute("name", "login")
        await expectStickyActions(submit)
        const form = code.closest("form")!
        await expect(form).toHaveAttribute("method", "post")
        await expect(form).toHaveAttribute("action", "/synthetic/login-action")
        const data = new FormData(form)
        await expect(data.get("otp")).toBe("654321")
        await expect(data.has("selectedCredentialId")).toBe(false)
        await expect(canvasElement.ownerDocument.documentElement.scrollWidth).toBeLessThanOrEqual(
            390
        )
    },
}

/** Several apps: the voter picks the one to read the code from; Keycloak's choice comes first. */
export const SeveralApps: Story = {
    args: {
        kcContext: {
            otpLogin: {
                userOtpCredentials: [
                    {id: "credential-1", userLabel: "Personal phone"},
                    {id: "credential-2", userLabel: "Work phone"},
                ],
                selectedCredentialId: "credential-2",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const group = canvas.getByRole("group", {name: "Choose the app to use"})
        const radios = within(group).getAllByRole("radio")
        await expect(radios.map((radio) => radio.getAttribute("value"))).toEqual([
            "credential-1",
            "credential-2",
        ])
        await expect(
            radios.every((radio) => radio.getAttribute("name") === "selectedCredentialId")
        ).toBe(true)
        await expect(canvas.getByRole("radio", {name: "Work phone"})).toBeChecked()
        await userEvent.click(canvas.getByRole("radio", {name: "Personal phone"}))
        const form = canvas.getByLabelText("Code from the app").closest("form")!
        await expect(new FormData(form).get("selectedCredentialId")).toBe("credential-1")
    },
}

/** Without Keycloak's choice, the first app is chosen. */
export const SeveralAppsNoneSelected: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("radio", {name: "label1"})).toBeChecked()
        const form = canvas.getByLabelText("Code from the app").closest("form")!
        await expect(new FormData(form).get("selectedCredentialId")).toBe("id1")
    },
}

/** A wrong code: the server's message at the field, said once. */
export const InvalidCode: Story = {
    args: {
        kcContext: {
            ...ONE_APP,
            messagesPerField: {
                exists: (field: string) => field === "totp",
                existsError: (...fields: string[]) => fields.includes("totp"),
                get: (field: string) => (field === "totp" ? "Invalid authenticator code." : ""),
            },
            message: {type: "error", summary: "Invalid authenticator code."},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const code = canvas.getByLabelText("Code from the app")
        await expect(code).toHaveAttribute("aria-invalid", "true")
        await expect(code).toHaveAccessibleDescription(`${INSTRUCTION} Invalid authenticator code.`)
        await expect(canvasElement.querySelector("#input-error-otp-code")).toHaveTextContent(
            "Invalid authenticator code."
        )
        await expect(canvasElement.querySelector("#kc-feedback")).toBeNull()
    },
}

/** An error for the page: the alert, which the field points to. */
export const PageError: Story = {
    args: {kcContext: {...ONE_APP, message: {type: "error", summary: "Synthetic page error."}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("alert")).toHaveTextContent("Synthetic page error.")
        const code = canvas.getByLabelText("Code from the app")
        await expect(code).toHaveAttribute("aria-invalid", "true")
        await expect(code).toHaveAccessibleDescription(`${INSTRUCTION} Synthetic page error.`)
    },
}

/** Another way to sign in, when the flow has one: its own form, which needs no code. */
export const TryAnotherWay: Story = {
    args: {
        kcContext: {
            ...ONE_APP,
            auth: {showTryAnotherWayLink: true},
            url: {loginAction: "/synthetic/login-action"},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const other = canvas.getByRole("button", {name: "Try another way"})
        await expect(other).toHaveAttribute("id", "try-another-way")
        const form = other.closest("form")!
        await expect(form).toHaveAttribute("id", "kc-select-try-another-way-form")
        await expect(form).toHaveAttribute("method", "post")
        await expect(form).toHaveAttribute("action", "/synthetic/login-action")
        await expect(new FormData(form).get("tryAnotherWay")).toBe("on")
        await expect(form.querySelector("#otp")).toBeNull()
    },
}

export const Spanish: Story = {
    args: {locale: "es", kcContext: {...ONE_APP, auth: {showTryAnotherWayLink: true}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const heading = await canvas.findByRole("heading", {level: 1})
        await expect(heading).toHaveTextContent("Introduzca el código de su app de autenticación")
        await expect(heading).toHaveAttribute("lang", "es")
        await expect(
            canvas.getByText(
                "Abra la app de autenticación en su teléfono e introduzca el código que muestra."
            )
        ).toBeVisible()
        await expect(canvas.getByLabelText("Código de la app")).toBeVisible()
        await expect(await canvas.findByRole("button", {name: "Enviar"})).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Probar de otra manera"})).toBeVisible()
    },
}
