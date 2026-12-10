// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, spyOn, userEvent, waitFor, within} from "storybook/test"
import {createKcPageStory} from "../KcPageStory"
import {expectStickyActions} from "../scanovate/stickyActions"
import {atViewport} from "../../../../test-support/storybook/viewport"

const {KcPageStory} = createKcPageStory({pageId: "enrollment-authenticator-app.ftl"})

const meta = {
    title: "Keycloak/Enrollment Authenticator App",
    component: KcPageStory,
} satisfies Meta<typeof KcPageStory>

export default meta

type Story = StoryObj<typeof meta>

const KEY = "JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP"

const detail = (canvasElement: HTMLElement, term: string) =>
    [...canvasElement.querySelectorAll("dt")].find((dt) => dt.textContent === term)
        ?.nextElementSibling

const phone = atViewport(390)

/** The three steps on a phone: the apps, the QR code or the key, and the code. */
export const Default: Story = {
    ...phone,
    args: {kcContext: {url: {loginAction: "/synthetic/login-action"}}},
    beforeEach: [
        phone.beforeEach,
        () => {
            const writeText = spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined)
            return () => writeText.mockRestore()
        },
    ],
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const heading = await canvas.findByRole("heading", {level: 1})
        await expect(heading).toHaveTextContent("Set up your authenticator app")
        await expect(
            canvas.getByText("Each time you sign in, you will enter a code from this app.")
        ).toBeVisible()
        const steps = canvasElement.querySelectorAll("#authenticator-app-steps > li")
        await expect(steps).toHaveLength(3)
        await expect(steps[0]).toHaveTextContent("Install one of these apps on your phone:")
        await expect(
            within(steps[0] as HTMLElement).getByText("Google Authenticator")
        ).toBeVisible()
        await expect(
            within(steps[0] as HTMLElement).getByText("Microsoft Authenticator")
        ).toBeVisible()

        const qr = canvas.getByRole("img", {name: "QR code for the authenticator app"})
        await expect(qr).toHaveAttribute("id", "authenticator-app-qr")
        await expect(qr.getAttribute("src")).toMatch(/^data:image\/png;base64,iVBORw0KGgo/)
        await expect(steps[1]).toContainElement(qr)
        await expect(
            canvas.getByText("If you can’t scan the code, enter these details in the app:")
        ).toBeVisible()
        await expect(canvasElement.querySelector("#authenticator-app-key")).toHaveTextContent(KEY)
        await expect(detail(canvasElement, "Account name")).toHaveTextContent("voter@example.org")
        await expect(detail(canvasElement, "Key")).toHaveTextContent(KEY)
        await expect(detail(canvasElement, "Type")).toHaveTextContent("Time-based")
        await expect(detail(canvasElement, "Algorithm")).toHaveTextContent("SHA1")
        await expect(detail(canvasElement, "Digits")).toHaveTextContent("6")
        await expect(detail(canvasElement, "Interval")).toHaveTextContent("30 seconds")

        // On a phone the QR code can't be scanned with the same phone: the key copies whole.
        await userEvent.click(canvas.getByRole("button", {name: "Copy key"}))
        await expect(navigator.clipboard.writeText).toHaveBeenCalledWith(KEY.replace(/ /g, ""))
        await waitFor(() => expect(canvas.getByRole("status")).toHaveTextContent("Key copied"))

        await expect(steps[2]).toHaveTextContent("Enter the 6-digit code the app shows.")
        const code = canvas.getByLabelText("Code from the app")
        await expect(code).toHaveAttribute("id", "totp")
        await expect(code).toHaveAttribute("name", "totp")
        await expect(code).toHaveAttribute("autocomplete", "one-time-code")
        await expect(code).toHaveAttribute("inputmode", "numeric")
        await expect(code).toBeRequired()
        await expect(code).toHaveAccessibleDescription("Enter the 6-digit code the app shows.")
        await userEvent.type(code, "12a3 456")
        await expect(code).toHaveValue("123456")

        const submit = canvas.getByRole("button", {name: "Submit"})
        await expect(submit).toHaveAttribute("id", "authenticator-app-submit")
        await expectStickyActions(submit)
        const form = code.closest("form")!
        await expect(form).toHaveAttribute("method", "post")
        await expect(form).toHaveAttribute("action", "/synthetic/login-action")
        await expect(new FormData(form).get("totp")).toBe("123456")
        await expect(canvasElement.ownerDocument.documentElement.scrollWidth).toBeLessThanOrEqual(
            390
        )
    },
}

/** A wrong code: the server's message under the field, which it describes. */
export const InvalidCode: Story = {
    args: {
        kcContext: {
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
        await expect(code).toHaveAccessibleDescription(
            "Enter the 6-digit code the app shows. Invalid authenticator code."
        )
        await expect(canvasElement.querySelector("#input-error-otp-code")).toBeVisible()
        // Said once, at the field.
        await expect(canvasElement.querySelector("#kc-feedback")).toBeNull()
    },
}

/** An error for the page, not the field: the alert, which the field points to. */
export const PageError: Story = {
    args: {kcContext: {message: {type: "error", summary: "Synthetic page error."}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("alert")).toHaveTextContent("Synthetic page error.")
        const code = canvas.getByLabelText("Code from the app")
        await expect(code).toHaveAttribute("aria-invalid", "true")
        await expect(code).toHaveAccessibleDescription(
            "Enter the 6-digit code the app shows. Synthetic page error."
        )
    },
}

/** Anything but a base64 image draws no QR code; the key still adds the account. */
export const NoQrCodeWithoutAnImage: Story = {
    args: {kcContext: {enrollmentAuthenticatorApp: {qrCode: "javascript:alert(1)"}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvasElement.querySelector("#authenticator-app-qr")).toBeNull()
        await expect(canvasElement.querySelector("#authenticator-app-key")).toHaveTextContent(KEY)
    },
}

/** Other settings come from the server: eight digits, a minute, SHA256. */
export const OtherSettings: Story = {
    args: {
        kcContext: {enrollmentAuthenticatorApp: {digits: 8, period: 60, algorithm: "SHA256"}},
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByText("Enter the 8-digit code the app shows.")).toBeVisible()
        await expect(detail(canvasElement, "Digits")).toHaveTextContent("8")
        await expect(detail(canvasElement, "Interval")).toHaveTextContent("60 seconds")
        await expect(detail(canvasElement, "Algorithm")).toHaveTextContent("SHA256")
        await expect(canvas.getByLabelText("Code from the app")).toHaveAttribute("maxlength", "8")
    },
}

export const Spanish: Story = {
    args: {locale: "es"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const heading = await canvas.findByRole("heading", {level: 1})
        await expect(heading).toHaveTextContent("Configure su app de autenticación")
        await expect(heading).toHaveAttribute("lang", "es")
        await expect(canvas.getByText("Instale una de estas apps en su teléfono:")).toBeVisible()
        // Keycloak's labels arrive with its Spanish bundle, after the page's own words.
        await waitFor(() =>
            expect(detail(canvasElement, "Tipo")).toHaveTextContent("Basado en el tiempo")
        )
        await expect(detail(canvasElement, "Intervalo")).toHaveTextContent("30 segundos")
        await expect(canvas.getByLabelText("Código de la app")).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Copiar la clave"})).toBeVisible()
    },
}

/** One code, one post: the button disables once the form submits, so a second click can't. */
export const SubmitsOnce: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await userEvent.type(canvas.getByLabelText("Code from the app"), "123456")
        const submit = canvas.getByRole("button", {name: "Submit"})
        const posts = {count: 0}
        submit.closest("form")!.addEventListener("submit", (event) => {
            event.preventDefault()
            posts.count += 1
        })
        await expect(submit).toBeEnabled()
        submit.click()
        await waitFor(() => expect(submit).toBeDisabled())
        submit.click()
        await expect(posts.count).toBe(1)
    },
}
