// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {KEYCLOAK_PROFILE_ATTRIBUTES} from "@sequentech/ui-test-kit/fixtures/keycloak"
import {createKcPageStory} from "../KcPageStory"
import {
    CredentialFieldPosition,
    MessageChannel,
    MessagingConsentScope,
    SecondFactor,
    type MessagingConsentPlacement,
} from "../KcContext"
import {expectStickyActions} from "../scanovate/stickyActions"

const {KcPageStory} = createKcPageStory({pageId: "register.ftl"})

const meta = {
    title: "Keycloak/Register",
    component: KcPageStory,
} satisfies Meta<typeof KcPageStory>

export default meta

type Story = StoryObj<typeof meta>

const attribute = (name: string, displayName: string, extra: Record<string, unknown> = {}) => ({
    name,
    displayName,
    required: false,
    readOnly: false,
    validators: {},
    annotations: {},
    ...extra,
})

const [colour, phone] = KEYCLOAK_PROFILE_ATTRIBUTES

// The annotations sequent-theme's registration form understands.
const annotated = {
    username: attribute("username", "${username}", {
        required: true,
        annotations: {
            passwordStrengthBar: "true",
            passwordHelperTextBefore: "At least 8 characters.",
            "html-attribute:style": "text-transform: uppercase",
            "html-attribute:autocomplete": "off",
        },
    }),
    [colour.name]: attribute(colour.name, colour.displayName, {
        annotations: colour.annotations,
        validators: colour.validations,
    }),
    country: attribute("country", "Country", {
        annotations: {inputType: "select", filterSelectAttribute: "post"},
        validators: {options: {options: ["PH", "ES"]}},
    }),
    post: attribute("post", "Post", {
        annotations: {
            inputType: "select",
            inputOptionLabels: {"PH-manila": "Manila", "PH-cebu": "Cebu", "ES-madrid": "Madrid"},
        },
        validators: {options: {options: ["PH-manila", "PH-cebu", "ES-madrid"]}},
    }),
    contact: attribute("contact", "Contact me by", {
        required: true,
        values: ["email"],
        annotations: {
            inputType: "multiselect-checkboxes",
            disableAttribute: "true",
            inputOptionLabels: {email: "Email", [phone.name]: "Phone"},
        },
        validators: {options: {options: ["email", phone.name]}},
    }),
    email: attribute("email", "${email}", {annotations: {inputType: "html5-email"}}),
    [phone.name]: attribute(phone.name, phone.displayName, {
        value: "+34600000000",
        annotations: {...phone.annotations, inputTypePattern: "\\+[0-9]{8,15}"},
    }),
    gender: attribute("gender", "Gender", {
        annotations: {inputType: "select-radiobuttons", default: "X"},
        validators: {options: {options: ["F", "M", "X"]}},
    }),
    dateOfBirth: attribute("dateOfBirth", "Date of birth", {
        annotations: {inputType: "html5-date", inputHelperTextAfter: "As in your passport."},
    }),
    embassy: attribute("embassy", "Embassy", {value: "Madrid PE"}),
    internal: attribute("internal", "Internal", {annotations: {hidden: "true"}}),
    secret: attribute("secret", "Secret"),
}

export const Default: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByRole("heading", {level: 1, name: "Register"})).toBeVisible()
        // Only the voting portal's enrollment has steps.
        await expect(canvas.queryByRole("progressbar")).toBeNull()
        const form = canvasElement.querySelector<HTMLFormElement>("#kc-register-form")!
        await expect(form).toHaveAttribute("method", "post")
        const names = [...form.querySelectorAll<HTMLInputElement>("input")].map(({name}) => name)
        await expect(names).toEqual([
            "username",
            "password",
            "password-confirm",
            "email",
            "firstName",
            "lastName",
        ])
        await expect(canvas.getByLabelText(/^Username/)).toBeRequired()
        await expect(canvas.getByLabelText(/^Password/)).toHaveAttribute(
            "autocomplete",
            "new-password"
        )
        const submit = canvas.getByRole("button", {name: "Register"})
        await expect(submit).toHaveAttribute("type", "submit")
        await expect(submit.closest("#kc-form-buttons")?.parentElement).toBe(form)
        await expectStickyActions(submit)
        await expect(canvas.getByRole("link", {name: /Back to Login/})).toBeVisible()
    },
}

// As voters see it: the first step of the enrollment.
export const Voting: Story = {
    args: {kcContext: {themeName: "sequent-ui-voting"}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByText("Step 1 of 4 · Your details")).toBeVisible()
        await expect(canvas.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "1")
        await expect(canvasElement.querySelector("#login-custom-css")).toBeNull()
    },
}

// A realm that restyles its login pages through the loginCustomCss localization text.
export const RealmCustomCss: Story = {
    args: {
        kcContext: {
            themeName: "sequent-ui-voting",
            sequent: {loginCustomCss: ".sequent-auth .auth-title { color: rgb(1, 2, 3); }"},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const title = await canvas.findByRole("heading", {level: 1})
        await expect(getComputedStyle(title).color).toBe("rgb(1, 2, 3)")
    },
}

// Keycloak's own registration form: one password field, no enrollment around it.
export const KeycloakRegistration: Story = {
    args: {
        kcContext: {
            themeName: "sequent-ui-voting",
            sequentRegistration: {formMode: undefined},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.queryByRole("progressbar")).toBeNull()
        await expect(canvas.getByLabelText(/^Password/)).toBeVisible()
        await expect(canvasElement.querySelector("#password-confirm")).toBeNull()
        await expect(canvas.queryByRole("link", {name: /Back to Login/})).toBeNull()
    },
}

export const PasswordVisibility: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const password = await canvas.findByLabelText(/^Password/)
        await userEvent.type(password, "synthetic")
        await expect(password).toHaveAttribute("type", "password")
        const [show] = canvas.getAllByRole("button", {name: "Show password"})
        await userEvent.click(show)
        await expect(password).toHaveAttribute("type", "text")
        await userEvent.click(canvas.getByRole("button", {name: "Hide password"}))
        await expect(password).toHaveAttribute("type", "password")
    },
}

export const CredentialFirst: Story = {
    args: {
        kcContext: {
            sequentRegistration: {credentialFieldPosition: CredentialFieldPosition.First},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const [first] = canvasElement.querySelectorAll("#kc-register-form input")
        await expect(first).toHaveAttribute("name", "password")
        await expect(first).toHaveFocus()
    },
}

export const NoPassword: Story = {
    args: {kcContext: {passwordRequired: false}},
    play: async ({canvasElement}) => {
        await within(canvasElement).findByRole("heading", {level: 1})
        await expect(canvasElement.querySelector("#password")).toBeNull()
    },
}

export const ServerErrors: Story = {
    args: {
        kcContext: {
            message: {type: "error", summary: "Fix the fields below."},
            messagesPerField: {
                exists: (field: string) => field === "global",
                existsError: (...fields: string[]) =>
                    fields.some((field) => ["email", "password-confirm"].includes(field)),
                get: (field: string) =>
                    field === "email" ? "Invalid email address." : "Passwords don't match.",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("alert")).toHaveTextContent("Fix the fields below.")
        const email = canvas.getByLabelText(/^Email/)
        await expect(email).toHaveAttribute("aria-invalid", "true")
        await expect(email).toHaveAccessibleDescription("Invalid email address.")
        await expect(canvasElement.querySelector("#password-confirm")).toHaveAccessibleDescription(
            "Passwords don't match."
        )
        await expect(canvasElement.querySelector("#input-error-username")).toBeNull()
    },
}

type PhoneOptions = {hiddenInput: () => {phone: string; country?: string}}

// Stand-ins for the scripts the theme's resources serve in Keycloak.
function installWidgets() {
    const destroyed: string[] = []
    window.zxcvbn = (password) => ({score: Math.min(4, Math.floor(password.length / 3))})
    window.intlTelInput = (input, options) => {
        const names = (options as PhoneOptions).hiddenInput()
        const wrapper = document.createElement("div")
        wrapper.className = "iti"
        input.before(wrapper)
        const number = document.createElement("input")
        number.type = "hidden"
        number.name = names.phone
        wrapper.append(input, number)
        const widget = {
            getNumber: () => input.value,
            destroy: () => {
                destroyed.push(names.phone)
                wrapper.before(input)
                wrapper.remove()
            },
        }
        input.form?.addEventListener("submit", () => (number.value = widget.getNumber()))
        return widget
    }
    return () => {
        delete window.zxcvbn
        delete window.intlTelInput
    }
}

export const ProfileAnnotations: Story = {
    args: {
        kcContext: {
            profile: {attributesByName: annotated},
            sequentRegistration: {hiddenAttributes: ["secret"], lockedAttributes: ["embassy"]},
        },
    },
    beforeEach: installWidgets,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})

        // Hidden by the authenticator or by its annotation.
        await expect(canvas.queryByLabelText("Secret")).toBeNull()
        await expect(canvas.queryByLabelText("Internal")).toBeNull()

        const username = canvas.getByLabelText(/^Username/)
        await expect(username).toHaveStyle({textTransform: "uppercase"})
        await expect(username).toHaveAttribute("autocomplete", "off")

        // The password follows the username, with what its annotations ask for.
        const password = canvas.getByLabelText(/^Password \*/)
        await expect(password).toHaveAccessibleDescription("At least 8 characters.")
        const strength = canvas.getByRole("progressbar", {name: "Password strength"})
        await expect(strength).toHaveAttribute("aria-valuenow", "0")
        await userEvent.type(password, "synthetic-password")
        await expect(strength).toHaveAttribute("aria-valuenow", "100")
        await expect(strength).toHaveAttribute("data-level", "STRONG")

        const select = canvas.getByLabelText("Synthetic colour")
        await expect(select).toHaveAccessibleDescription("Synthetic helper text")
        await expect([...(select as HTMLSelectElement).options].map(({value}) => value)).toEqual([
            "",
            "red",
            "green",
        ])

        // Choosing a country narrows the posts to its own and picks the first.
        const post = canvas.getByLabelText("Post") as HTMLSelectElement
        await expect(post.options).toHaveLength(4)
        await userEvent.selectOptions(canvas.getByLabelText("Country"), "PH")
        await expect([...post.options].map(({text}) => text)).toEqual(["", "Manila", "Cebu"])
        await expect(post).toHaveValue("PH-manila")

        // The contact options lock the fields they name.
        const contact = within(canvas.getByRole("group", {name: /^Contact me by/}))
        const email = canvasElement.querySelector<HTMLInputElement>("#email")!
        const number = canvasElement.querySelector<HTMLInputElement>("input[type='tel']")!
        await expect(email).toBeRequired()
        await expect(email).not.toHaveAttribute("readonly")
        await expect(number).toHaveAttribute("readonly")
        await expect(number).toHaveValue("")
        await userEvent.type(email, "voter@example.test")
        await userEvent.click(contact.getByLabelText("Email"))
        await expect(email).toHaveAttribute("readonly")
        await expect(email).toHaveValue("")
        // None is checked: the first one carries the group's requirement.
        const first = contact.getByLabelText<HTMLInputElement>("Email")
        await expect(first.required).toBe(true)
        await userEvent.click(contact.getByLabelText("Phone"))
        await expect(number).not.toHaveAttribute("readonly")
        await expect(number).toBeRequired()
        await expect(first.required).toBe(false)

        // The widget posts the number under the attribute's name.
        await expect(number).toHaveAttribute("name", "synthetic-phone-input")
        await expect(number.closest(".iti")).not.toBeNull()
        await expect(number).not.toHaveAttribute("pattern")
        await userEvent.type(number, "600")
        await expect(number.validity.customError).toBe(true)
        await userEvent.clear(number)
        await userEvent.type(number, "+34600000000")
        await expect(number.validity.valid).toBe(true)

        await expect(canvas.getByRole("radio", {name: "X"})).toBeChecked()
        await userEvent.click(canvas.getByRole("radio", {name: "F"}))
        await expect(canvas.getByRole("radio", {name: "X"})).not.toBeChecked()

        const birth = canvas.getByLabelText("Date of birth")
        await expect(birth).toHaveAttribute("type", "date")
        await expect(birth).toHaveAttribute("max", "9999-12-31")
        await expect(birth).toHaveAccessibleDescription("As in your passport.")

        // From a read-only login hint: posted as it came.
        const embassy = canvas.getByLabelText("Embassy")
        await expect(embassy).toHaveAttribute("readonly")
        await expect(embassy).toHaveValue("Madrid PE")
    },
}

// Without the theme's scripts the fields still work: a plain phone input
// under the attribute's name, with its pattern.
export const WithoutWidgets: Story = {
    args: {kcContext: {profile: {attributesByName: annotated}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const number = canvasElement.querySelector<HTMLInputElement>("input[type='tel']")!
        await waitFor(() => expect(number).toHaveAttribute("name", "synthetic-phone"))
        await expect(number).toHaveAttribute("pattern", "\\+[0-9]{8,15}")
        await expect(canvas.queryByRole("progressbar", {name: "Password strength"})).toBeNull()
    },
}

export const Spanish: Story = {
    args: {locale: "es", kcContext: {themeName: "sequent-ui-voting"}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByText("Paso 1 de 4 · Sus datos")).toBeVisible()
    },
}

// The enrollment's channel choice: two synthetic Posts, one offering every channel, one fewer.
const CHANNEL_CHOICE = {
    themeName: "sequent-ui-voting" as const,
    profile: {
        attributesByName: {
            post: attribute("post", "Post", {
                annotations: {
                    inputType: "select",
                    inputOptionLabels: {
                        "post-a": "Synthetic Embassy A",
                        "post-b": "Synthetic Consulate B",
                    },
                },
                validators: {options: {options: ["post-a", "post-b"]}},
            }),
        },
    },
    messagingPostAttribute: "post",
    // Before a Post is chosen: the channels every Post offers, in Keycloak's order.
    messagingChannels: [MessageChannel.Email, MessageChannel.Sms],
    messagingChannelsByPost: {
        "post-a": [
            MessageChannel.Email,
            MessageChannel.Sms,
            MessageChannel.Messenger,
            MessageChannel.Viber,
            MessageChannel.WhatsApp,
        ],
        "post-b": [MessageChannel.Sms, MessageChannel.Email, MessageChannel.WhatsApp],
    },
    messagingOrganization: "Synthetic Commission",
    messagingConsentVersion: "1",
    messagingPage: "Synthetic Page",
}

const channelValues = (canvasElement: HTMLElement) =>
    [
        ...within(canvasElement)
            .getByRole("radiogroup", {name: /Get codes and updates by/})
            .querySelectorAll<HTMLInputElement>("input[type='radio']"),
    ].map(({value}) => value)

const choosePost = async (canvasElement: HTMLElement, post: string) =>
    userEvent.selectOptions(within(canvasElement).getByLabelText(/^Post/), post)

/** The list follows the Post the voter picks, always in the ticket's channel order. */
export const ChannelChoiceFollowsThePost: Story = {
    args: {kcContext: CHANNEL_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(channelValues(canvasElement)).toEqual(["SMS", "EMAIL"])
        await choosePost(canvasElement, "post-a")
        await expect(channelValues(canvasElement)).toEqual([
            "WHATSAPP",
            "VIBER",
            "MESSENGER",
            "SMS",
            "EMAIL",
        ])
        await expect(canvas.queryByText(/can reach you/)).toBeNull()
        await choosePost(canvasElement, "post-b")
        await expect(channelValues(canvasElement)).toEqual(["WHATSAPP", "SMS", "EMAIL"])
        await expect(
            canvas.getByText("The ways Synthetic Consulate B can reach you.")
        ).toBeVisible()
        // Every channel has the shared icon.
        await expect(
            canvasElement.querySelectorAll(".auth-channel-option [data-channel]")
        ).toHaveLength(3)
    },
}

/** Only the chosen channel's number and consent are on the form; there is no notice choice. */
export const ChannelChoiceNumberAndConsent: Story = {
    args: {kcContext: CHANNEL_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "WhatsApp"}))
        const number = canvas.getByLabelText(/^WhatsApp number/)
        await expect(number).toBeRequired()
        await expect(number).toHaveAttribute("name", "sequent.whatsapp-number")
        await expect(number).toHaveAccessibleDescription(
            "Synthetic Commission will send codes and election notices to this number."
        )
        const consent = canvas.getByRole("checkbox", {
            name: "I agree that Synthetic Commission sends me codes and election notices by WhatsApp.",
        })
        await expect(consent).toBeRequired()
        await expect(consent).toHaveAttribute("value", "1:WHATSAPP")
        await userEvent.type(number, "+15550000999")
        await userEvent.click(consent)

        // Another channel replaces the number and the consent: nothing typed for WhatsApp is sent.
        await userEvent.click(canvas.getByRole("radio", {name: "Viber"}))
        await expect(canvas.queryByLabelText(/^WhatsApp number/)).toBeNull()
        await expect(canvas.getByLabelText(/^Viber number/)).toHaveValue("")
        const form = canvasElement.querySelector<HTMLFormElement>("#kc-register-form")!
        const data = new FormData(form)
        await expect(data.get("sequent.otp-channel")).toBe("VIBER")
        await expect(data.get("sequent.whatsapp-number")).toBeNull()
        await expect(data.getAll("sequent.message-consent")).toEqual([])
        await expect(data.get("sequent.notice-channel")).toBeNull()
        await expect(canvas.queryByText(/notices to my/)).toBeNull()
    },
}

// The SMS number is the profile's phone; WhatsApp and Viber ask for their own.
const PHONE_CHOICE = {
    ...CHANNEL_CHOICE,
    profile: {
        attributesByName: {
            ...CHANNEL_CHOICE.profile.attributesByName,
            mobile: attribute("mobile", "Mobile", {annotations: {inputType: "tel"}}),
        },
    },
}

/**
 * WhatsApp and Viber numbers get the SMS number's prefix selector, and post what it posts for
 * the same input.
 */
export const ChannelNumbersUseThePhonePrefixSelector: Story = {
    args: {kcContext: PHONE_CHOICE},
    beforeEach: installWidgets,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        const form = registerForm(canvasElement)
        const sms = canvasElement.querySelector<HTMLInputElement>("#mobile")!
        await waitFor(() => expect(sms.closest(".iti")).not.toBeNull())
        await userEvent.type(sms, "+15550000999")
        for (const [channel, field] of [
            ["WhatsApp", "sequent.whatsapp-number"],
            ["Viber", "sequent.viber-number"],
        ]) {
            await userEvent.click(canvas.getByRole("radio", {name: channel}))
            const number = canvas.getByLabelText(new RegExp(`^${channel} number`))
            await waitFor(() => expect(number.closest(".iti")).not.toBeNull())
            await expect(number).toBeRequired()
            await expect(number).toHaveAttribute("name", `${field}-input`)
            await userEvent.type(number, "+15550000999")
            form.dispatchEvent(new Event("submit", {cancelable: true}))
            const data = new FormData(form)
            await expect(data.get(field)).toBe("+15550000999")
            await expect(data.get(field)).toBe(data.get("mobile"))
        }
    },
}

/** A channel the new Post doesn't offer is no longer chosen, and its fields go. */
export const ChannelChoiceDropsAChannelThePostLacks: Story = {
    args: {kcContext: CHANNEL_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Viber"}))
        await expect(canvas.getByLabelText(/^Viber number/)).toBeVisible()
        await choosePost(canvasElement, "post-b")
        await expect(canvas.queryByRole("radio", {checked: true})).toBeNull()
        await expect(canvas.queryByLabelText(/^Viber number/)).toBeNull()
    },
}

/** Messenger needs no number: the voter connects the Page's chat on the next step. */
export const ChannelChoiceMessenger: Story = {
    args: {kcContext: CHANNEL_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Facebook Messenger"}))
        await expect(canvasElement.querySelector("#messenger-connect-help")).toHaveTextContent(
            "Connect Messenger Open Synthetic Page and tap Get Started to get your code."
        )
        await expect(canvasElement.querySelector("input[type='tel']")).toBeNull()
        await expect(
            canvas.getByRole("checkbox", {
                name: "I agree that Synthetic Commission sends me codes and election notices by Facebook Messenger.",
            })
        ).toHaveAttribute("value", "1:MESSENGER")
    },
}

/** A Post with one channel has it chosen already. */
export const ChannelChoiceSingleChannel: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            messagingChannels: [MessageChannel.Email],
            messagingChannelsByPost: {},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("radio", {name: "Email"})).toBeChecked()
    },
}

export const ChannelChoiceErrors: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            messagesPerField: {
                exists: () => false,
                existsError: (...fields: string[]) => fields.includes("sequent.otp-channel"),
                get: () => "Choose how to get your verification code.",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const group = canvas.getByRole("radiogroup", {name: /Get codes and updates by/})
        await expect(group).toHaveAttribute("aria-invalid", "true")
        await expect(group).toHaveAccessibleDescription("Choose how to get your verification code.")
    },
}

export const ChannelChoiceSpanish: Story = {
    args: {locale: "es", kcContext: CHANNEL_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(
            canvas.getByRole("radiogroup", {name: /Recibir códigos y avisos por/})
        ).toBeVisible()
        await choosePost(canvasElement, "post-b")
        await expect(
            canvas.getByText("Las formas en que Synthetic Consulate B puede contactarle.")
        ).toBeVisible()
    },
}

// An explicit opt-in to show Email's consent before the submit button. Synthetic notice only: no
// real notice, legal wording or shipped configuration.
const CONSENT_OPT_IN: MessagingConsentPlacement = {
    beforeSubmit: true,
    scope: MessagingConsentScope.Transactional,
    consentVersion: "1",
    consentLabel: {
        en: "I agree that Synthetic Commission sends me codes and election notices by Email.",
    },
    notice: {en: "Synthetic notice about codes sent by email."},
}
const CHANNEL_CHOICE_OPT_IN = {...CHANNEL_CHOICE, messagingConsentPlacement: CONSENT_OPT_IN}
const consentLabel = (channel: string) =>
    `I agree that Synthetic Commission sends me codes and election notices by ${channel}.`
const EMAIL_CONSENT = consentLabel("Email")
const OPT_IN_EMAIL_CONSENT = CONSENT_OPT_IN.consentLabel.en
const SMS_CONSENT = consentLabel("SMS")

const registerForm = (canvasElement: HTMLElement) =>
    canvasElement.querySelector<HTMLFormElement>("#kc-register-form")!

/** The consent sits with the channel choice: no slot, no notice. */
async function expectConsentInPlace(canvasElement: HTMLElement, name: string, keepsNotice = false) {
    const consent = await within(canvasElement).findByRole("checkbox", {name})
    await expect(consent.closest("#messaging-channel-choice")).not.toBeNull()
    await expect(consent.closest("[data-consent-placement]")).toHaveAttribute(
        "data-consent-placement",
        "inline"
    )
    if (!keepsNotice) {
        await expect(canvasElement.querySelector("#message-consent-notice")).toBeNull()
    }
    return consent
}

/** With the opt-in and Email chosen, the same consent ends the form, before its submit button. */
export const ConsentBeforeSubmitOptIn: Story = {
    args: {kcContext: CHANNEL_CHOICE_OPT_IN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const form = registerForm(canvasElement)
        const slot = form.querySelector("#messaging-consent-before-submit")!
        await expect(slot.parentElement?.nextElementSibling).toHaveAttribute(
            "id",
            "kc-form-buttons"
        )
        await expect(slot).toBeEmptyDOMElement()

        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Email"}))
        const consent = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await waitFor(() => expect(slot).toContainElement(consent))
        await expect(consent.closest("#messaging-channel-choice")).toBeNull()
        await expect(consent.closest("form")).toBe(form)
        await expect(consent).not.toBeChecked()
        await expect(consent).toBeRequired()
        await expect(consent).toHaveAttribute("name", "sequent.message-consent")
        await expect(consent).toHaveAttribute("value", "1:EMAIL")
        // A separate notice beside it, not part of its label, in the language it was approved in.
        const notice = form.querySelector("#message-consent-notice")!
        await expect(notice).toHaveTextContent("Synthetic notice about codes sent by email.")
        await expect(notice).toHaveAttribute("lang", "en")
        await expect(consent).toHaveAccessibleName(OPT_IN_EMAIL_CONSENT)
        await expect(consent).toHaveAccessibleDescription(
            "Synthetic notice about codes sent by email."
        )

        await userEvent.click(consent)
        await expect(consent).toBeChecked()
        await expect(new FormData(form).getAll("sequent.message-consent")).toEqual(["1:EMAIL"])

        // Another channel: its consent is in place, unchecked; the slot is empty again.
        await userEvent.click(canvas.getByRole("radio", {name: "SMS"}))
        const sms = await expectConsentInPlace(canvasElement, SMS_CONSENT, true)
        await expect(notice).toBeVisible()
        await expect(sms).not.toBeChecked()
        await expect(slot).toBeEmptyDOMElement()
        await expect(new FormData(form).getAll("sequent.message-consent")).toEqual([])

        // Back to Email: the consent moves again, unchecked.
        await userEvent.click(canvas.getByRole("radio", {name: "Email"}))
        const again = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await waitFor(() => expect(slot).toContainElement(again))
        await expect(again).not.toBeChecked()
    },
}

/** A Post whose one channel is Email: chosen already, its consent before the submit button. */
export const ConsentBeforeSubmitSingleEmail: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE_OPT_IN,
            messagingChannels: [MessageChannel.Email],
            messagingChannelsByPost: {},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const slot = canvasElement.querySelector("#messaging-consent-before-submit")!
        const consent = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await waitFor(() => expect(slot).toContainElement(consent))
        await expect(consent).not.toBeChecked()
    },
}

/** The server's error stays with the moved consent, after the notice in its description. */
export const ConsentBeforeSubmitErrors: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE_OPT_IN,
            messagingChannels: [MessageChannel.Email],
            messagingChannelsByPost: {},
            messagesPerField: {
                exists: () => false,
                existsError: (...fields: string[]) => fields.includes("sequent.message-consent"),
                get: () => "Synthetic consent error.",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const slot = canvasElement.querySelector("#messaging-consent-before-submit")!
        const consent = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await waitFor(() => expect(slot).toContainElement(consent))
        await expect(consent).toHaveAttribute("aria-invalid", "true")
        await expect(consent).toHaveAccessibleDescription(
            "Synthetic notice about codes sent by email. Synthetic consent error."
        )
        await expect(slot.querySelector("#input-error-message-consent")).not.toBeNull()
    },
}

/** Error rendering may restore consent once, never after switching away and back. */
export const ConsentBeforeSubmitDoesNotRestoreAfterChannelChange: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE_OPT_IN,
            messagingChannels: [MessageChannel.Email, MessageChannel.Sms],
            messagingChannelsByPost: {},
            messagingFormData: {
                "sequent.otp-channel": "EMAIL",
                "sequent.message-consent": "1:EMAIL",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const form = registerForm(canvasElement)
        const consent = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await expect(consent).toBeChecked()
        await userEvent.click(canvas.getByRole("radio", {name: "SMS"}))
        await userEvent.click(canvas.getByRole("radio", {name: "Email"}))
        const replaced = await canvas.findByRole("checkbox", {name: OPT_IN_EMAIL_CONSENT})
        await expect(replaced).not.toBeChecked()
        await expect(new FormData(form).getAll("sequent.message-consent")).toEqual([])
    },
}

/** A wording mismatch falls back without dropping the separately approved privacy notice. */
export const ConsentWordingMismatchKeepsPrivacyNotice: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE_OPT_IN,
            messagingChannels: [MessageChannel.Email],
            messagingChannelsByPost: {},
            messagingOrganization: "Another synthetic commission",
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvasElement.querySelector("#messaging-consent-before-submit")).toBeNull()
        await expectConsentInPlace(
            canvasElement,
            "I agree that Another synthetic commission sends me codes and election notices by Email.",
            true
        )
        await expect(canvasElement.querySelector("#message-consent-notice")).toBeVisible()
    },
}

/** Without the opt-in, Email's consent stays with the channel choice, as before. */
export const ConsentInPlaceWithoutOptIn: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            messagingChannels: [MessageChannel.Email],
            messagingChannelsByPost: {},
        },
    },
    play: async ({canvasElement}) => {
        await within(canvasElement).findByRole("heading", {level: 1})
        await expect(canvasElement.querySelector("#messaging-consent-before-submit")).toBeNull()
        const consent = await expectConsentInPlace(canvasElement, EMAIL_CONSENT)
        await expect(consent).not.toBeChecked()
        await expect(consent).not.toHaveAttribute("aria-describedby")
    },
}

const fallbackPlay = async ({canvasElement}: {canvasElement: HTMLElement}) => {
    await within(canvasElement).findByRole("heading", {level: 1})
    await expect(canvasElement.querySelector("#messaging-consent-before-submit")).toBeNull()
    await choosePost(canvasElement, "post-a")
    await userEvent.click(within(canvasElement).getByRole("radio", {name: "Email"}))
    await expectConsentInPlace(canvasElement, EMAIL_CONSENT)
}

// Passed as a variable: termsOfService isn't part of this page's typed context.
const WITH_TERMS_OF_SERVICE = {...CHANNEL_CHOICE_OPT_IN, termsOfService: false}

/** Terms of service on the page, whatever their value: the consent never moves. */
export const ConsentInPlaceWithTermsOfService: Story = {
    args: {kcContext: WITH_TERMS_OF_SERVICE},
    play: fallbackPlay,
}

/** Terms of service as a profile field: it stays as it is, and the consent never moves. */
export const ConsentInPlaceWithTermsOfServiceField: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE_OPT_IN,
            profile: {
                attributesByName: {
                    ...CHANNEL_CHOICE.profile.attributesByName,
                    termsOfService: attribute("termsOfService", "Synthetic terms", {
                        required: true,
                        annotations: {
                            inputType: "multiselect-checkboxes",
                            inputOptionLabels: {agree: "Synthetic privacy acknowledgment"},
                        },
                        validators: {options: {options: ["agree"]}},
                    }),
                },
            },
        },
    },
    play: async (context) => {
        await fallbackPlay(context)
        const canvas = within(context.canvasElement)
        const terms = canvas.getByRole("checkbox", {name: "Synthetic privacy acknowledgment"})
        await expect(terms).toBeRequired()
        await expect(terms).not.toBeChecked()
        await expect(canvas.getAllByRole("checkbox")).toHaveLength(2)
    },
}

/** An opt-in that isn't declared transactional keeps the consent in place. */
export const ConsentInPlaceWithOtherScope: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            messagingConsentPlacement: {
                ...CONSENT_OPT_IN,
                // What an untyped server might send.
                scope: "MARKETING" as unknown as MessagingConsentScope,
            },
        },
    },
    play: fallbackPlay,
}

/** An empty notice keeps the consent in place. */
export const ConsentInPlaceWithEmptyNotice: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            messagingConsentPlacement: {...CONSENT_OPT_IN, notice: {en: " "}},
        },
    },
    play: fallbackPlay,
}

/** No approved notice in the page's language: none is made up, and the consent stays in place. */
export const ConsentInPlaceWithoutNoticeInLanguage: Story = {
    args: {locale: "es", kcContext: CHANNEL_CHOICE_OPT_IN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvasElement.querySelector("#messaging-consent-before-submit")).toBeNull()
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Email"}))
        await expectConsentInPlace(
            canvasElement,
            "Acepto que Synthetic Commission me envíe códigos y avisos electorales por Email."
        )
    },
}

/** Shown again with errors, the form keeps the channel, number and consent the voter sent. */
export const ChannelChoiceKeepsWhatWasSubmitted: Story = {
    args: {
        kcContext: {
            ...CHANNEL_CHOICE,
            profile: {
                attributesByName: {
                    post: {...CHANNEL_CHOICE.profile.attributesByName.post, values: ["post-b"]},
                },
            },
            messagingFormData: {
                "sequent.otp-channel": "WHATSAPP",
                "sequent.whatsapp-number": "+15550000999",
                "sequent.message-consent": "1:WHATSAPP",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("radio", {name: "WhatsApp"})).toBeChecked()
        await expect(canvas.getByLabelText(/^WhatsApp number/)).toHaveValue("+15550000999")
        await expect(canvas.getByRole("checkbox", {name: /by WhatsApp\./})).toBeChecked()
    },
}

// The authenticator app as the second factor: the code that confirms the address goes to Email, so
// only a Post that offers Email offers the app. Email is optional until a choice needs it.
const APP_CHOICE = {
    ...CHANNEL_CHOICE,
    profile: {
        attributesByName: {
            email: attribute("email", "${email}", {required: false}),
            post: CHANNEL_CHOICE.profile.attributesByName.post,
        },
    },
    messagingChannels: [MessageChannel.Sms],
    messagingChannelsByPost: {
        "post-a": [MessageChannel.Email, MessageChannel.Sms],
        "post-b": [MessageChannel.Sms, MessageChannel.WhatsApp],
    },
    messagingSecondFactors: [SecondFactor.MessageCode, SecondFactor.AuthenticatorApp],
}
const APP_HELP =
    "We will email you a code to confirm your address. Then you will set up Google Authenticator or Microsoft Authenticator, which gives you a code each time you sign in."

const emailField = (canvasElement: HTMLElement) =>
    canvasElement.querySelector<HTMLInputElement>("#email")!

const emailMarkedRequired = (canvasElement: HTMLElement) =>
    canvasElement.querySelector("label[for='email'] .auth-required") !== null

/** Offered by the flow and the Post, the app comes last, after the channels. */
export const AuthenticatorAppFollowsThePost: Story = {
    args: {kcContext: APP_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.queryByRole("radio", {name: "Authenticator app"})).toBeNull()
        await choosePost(canvasElement, "post-a")
        const group = canvas.getByRole("radiogroup", {name: /Get codes and updates by/})
        const radios = within(group).getAllByRole("radio")
        await expect(radios.map((radio) => radio.id)).toEqual([
            "otp-channel-SMS",
            "otp-channel-EMAIL",
            "otp-channel-AUTHENTICATOR_APP",
        ])
        await expect(radios[2]).toHaveAccessibleName("Authenticator app")
        await expect(radios[2]).toHaveAttribute("value", "EMAIL")
        await expect(radios[2].closest("label")?.querySelector("svg")).not.toBeNull()

        // A Post without Email doesn't offer it.
        await choosePost(canvasElement, "post-b")
        await expect(canvas.queryByRole("radio", {name: "Authenticator app"})).toBeNull()
        await expect(channelValues(canvasElement)).toEqual(["WHATSAPP", "SMS"])
    },
}

/** A flow that offers only codes by message has no app option. */
export const AuthenticatorAppNotOffered: Story = {
    args: {kcContext: {...APP_CHOICE, messagingSecondFactors: [SecondFactor.MessageCode]}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await expect(channelValues(canvasElement)).toEqual(["SMS", "EMAIL"])
        await expect(canvas.queryByRole("radio", {name: "Authenticator app"})).toBeNull()
    },
}

/** The app sends Email with its consent and the app as the second factor, and needs the email. */
export const AuthenticatorAppChoice: Story = {
    args: {kcContext: APP_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await expect(emailField(canvasElement)).not.toBeRequired()
        await expect(emailMarkedRequired(canvasElement)).toBe(false)

        const app = canvas.getByRole("radio", {name: "Authenticator app"})
        await userEvent.click(app)
        await expect(app).toBeChecked()
        await expect(canvas.getByRole("radio", {name: "Email"})).not.toBeChecked()
        await expect(canvas.getByText(APP_HELP)).toBeVisible()
        await expect(app).toHaveAccessibleDescription(APP_HELP)
        await expect(emailField(canvasElement)).toBeRequired()
        await expect(emailMarkedRequired(canvasElement)).toBe(true)

        const consent = canvas.getByRole("checkbox", {name: EMAIL_CONSENT})
        await expect(consent).toHaveAttribute("value", "1:EMAIL")
        await userEvent.click(consent)
        const data = new FormData(registerForm(canvasElement))
        await expect(data.get("sequent.otp-channel")).toBe("EMAIL")
        await expect(data.get("sequent.second-factor")).toBe("AUTHENTICATOR_APP")
        await expect(data.getAll("sequent.message-consent")).toEqual(["1:EMAIL"])
    },
}

/** Moving to a channel drops the app's help, and codes by message are the second factor. */
export const AuthenticatorAppThenAChannel: Story = {
    args: {kcContext: APP_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Authenticator app"}))
        await userEvent.click(canvas.getByRole("radio", {name: "SMS"}))
        await expect(canvas.queryByText(APP_HELP)).toBeNull()
        await expect(emailField(canvasElement)).not.toBeRequired()
        let data = new FormData(registerForm(canvasElement))
        await expect(data.get("sequent.otp-channel")).toBe("SMS")
        await expect(data.get("sequent.second-factor")).toBe("MESSAGE_CODE")

        // Email by message needs the email too.
        await userEvent.click(canvas.getByRole("radio", {name: "Email"}))
        await expect(canvas.queryByText(APP_HELP)).toBeNull()
        await expect(emailField(canvasElement)).toBeRequired()
        await expect(emailMarkedRequired(canvasElement)).toBe(true)
        data = new FormData(registerForm(canvasElement))
        await expect(data.get("sequent.otp-channel")).toBe("EMAIL")
        await expect(data.get("sequent.second-factor")).toBe("MESSAGE_CODE")
    },
}

// A realm's loginCustomCss that shows the email block only for codes by Email, as rc.66's did:
// it forgot the app, which needs the email too.
const EMAIL_ONLY_FOR_EMAIL_CSS = `
#kc-register-form div:has(> label[for='email']) { display: none; }
#kc-register-form:has(#otp-channel-EMAIL:checked) div:has(> label[for='email']) { display: block; }
`
const APP_CHOICE_WITH_REALM_CSS = {
    ...APP_CHOICE,
    sequent: {loginCustomCss: EMAIL_ONLY_FOR_EMAIL_CSS},
}

const submitButton = (canvasElement: HTMLElement) =>
    registerForm(canvasElement).querySelector<HTMLButtonElement>("button[type='submit']")!

const invalidControls = (canvasElement: HTMLElement) =>
    [...registerForm(canvasElement).querySelectorAll<HTMLInputElement>(":invalid")].map(
        (control) => control.name || control.id
    )

/** The mock's default profile and password, filled with synthetic values. */
const fillDefaults = async (canvasElement: HTMLElement) => {
    const values: Record<string, string> = {
        username: "synthetic-voter",
        firstName: "Synthetic",
        lastName: "Voter",
        password: "Synthetic-pass-1",
        "password-confirm": "Synthetic-pass-1",
    }
    for (const [id, value] of Object.entries(values)) {
        await userEvent.type(canvasElement.querySelector<HTMLInputElement>(`#${id}`)!, value)
    }
}

/** Records whether the browser lets the form submit, without leaving the page. */
const watchSubmit = (canvasElement: HTMLElement) => {
    const submitted = {count: 0}
    registerForm(canvasElement).addEventListener("submit", (event) => {
        event.preventDefault()
        submitted.count += 1
    })
    return submitted
}

/**
 * Realm CSS can't hide the email the app requires: it stays on screen and required, and the
 * form submits.
 */
export const AuthenticatorAppEmailShownDespiteRealmCss: Story = {
    args: {kcContext: APP_CHOICE_WITH_REALM_CSS},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const submitted = watchSubmit(canvasElement)
        await choosePost(canvasElement, "post-a")
        // Optional, the email follows the realm's CSS.
        await expect(emailField(canvasElement)).not.toBeVisible()

        await userEvent.click(canvas.getByRole("radio", {name: "Authenticator app"}))
        await expect(emailField(canvasElement)).toBeVisible()
        await expect(emailField(canvasElement)).toBeRequired()
        await expect(emailMarkedRequired(canvasElement)).toBe(true)

        await userEvent.type(emailField(canvasElement), "voter@example.test")
        await userEvent.click(canvas.getByRole("checkbox", {name: EMAIL_CONSENT}))
        await fillDefaults(canvasElement)
        await expect(invalidControls(canvasElement)).toEqual([])
        await userEvent.click(submitButton(canvasElement))
        await waitFor(() => expect(submitted.count).toBe(1))
        const data = new FormData(registerForm(canvasElement))
        await expect(data.get("email")).toBe("voter@example.test")
        await expect(data.get("sequent.second-factor")).toBe("AUTHENTICATOR_APP")
    },
}

/** With SMS the email isn't required, so the realm's CSS may hide it and the form submits. */
export const SmsEmailOptionalUnderRealmCss: Story = {
    args: {kcContext: APP_CHOICE_WITH_REALM_CSS},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const submitted = watchSubmit(canvasElement)
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "SMS"}))
        await expect(emailField(canvasElement)).not.toBeRequired()
        await expect(emailMarkedRequired(canvasElement)).toBe(false)
        await expect(emailField(canvasElement)).not.toBeVisible()

        await userEvent.click(canvas.getByRole("checkbox", {name: SMS_CONSENT}))
        await fillDefaults(canvasElement)
        await expect(invalidControls(canvasElement)).toEqual([])
        await userEvent.click(submitButton(canvasElement))
        await waitFor(() => expect(submitted.count).toBe(1))
    },
}

/**
 * Realm CSS that hides the input itself, where the page can't show it: the browser still submits,
 * and the server's validation answers, instead of refusing the form with no message.
 */
export const HiddenRequiredFieldNeverBlocksSubmit: Story = {
    args: {
        kcContext: {
            ...APP_CHOICE,
            sequent: {loginCustomCss: "#email { display: none !important; }"},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        const submitted = watchSubmit(canvasElement)
        await choosePost(canvasElement, "post-a")
        await userEvent.click(canvas.getByRole("radio", {name: "Authenticator app"}))
        await expect(emailField(canvasElement)).toBeRequired()
        await userEvent.click(canvas.getByRole("checkbox", {name: EMAIL_CONSENT}))
        await fillDefaults(canvasElement)
        // Required, empty and hidden: the browser alone would refuse the form.
        await expect(invalidControls(canvasElement)).toEqual(["email"])
        await userEvent.click(submitButton(canvasElement))
        await waitFor(() => expect(submitted.count).toBe(1))
    },
}

/** Shown again with errors, the form keeps the app chosen, with Email's consent. */
export const AuthenticatorAppKeepsWhatWasSubmitted: Story = {
    args: {
        kcContext: {
            ...APP_CHOICE,
            profile: {
                attributesByName: {
                    ...APP_CHOICE.profile.attributesByName,
                    post: {...APP_CHOICE.profile.attributesByName.post, values: ["post-a"]},
                },
            },
            messagingFormData: {
                "sequent.otp-channel": "EMAIL",
                "sequent.second-factor": "AUTHENTICATOR_APP",
                "sequent.message-consent": "1:EMAIL",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await expect(canvas.getByRole("radio", {name: "Authenticator app"})).toBeChecked()
        await expect(canvas.getByRole("radio", {name: "Email"})).not.toBeChecked()
        await expect(canvas.getByText(APP_HELP)).toBeVisible()
        await expect(canvas.getByRole("checkbox", {name: EMAIL_CONSENT})).toBeChecked()
        await expect(new FormData(registerForm(canvasElement)).get("sequent.second-factor")).toBe(
            "AUTHENTICATOR_APP"
        )
    },
}

/** The option and its help in Spanish. */
export const AuthenticatorAppSpanish: Story = {
    args: {locale: "es", kcContext: APP_CHOICE},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1})
        await choosePost(canvasElement, "post-a")
        const app = canvas.getByRole("radio", {name: "App de autenticación"})
        await expect(app.closest("label")?.querySelector("[lang]")).toHaveAttribute("lang", "es")
        await userEvent.click(app)
        await expect(
            canvas.getByText(
                "Le enviaremos un código por email para confirmar su dirección. Después configurará Google Authenticator o Microsoft Authenticator, que le dará un código cada vez que inicie sesión."
            )
        ).toHaveAttribute("lang", "es")
    },
}
