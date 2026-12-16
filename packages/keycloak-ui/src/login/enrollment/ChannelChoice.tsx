// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useState} from "react"
import {createPortal} from "react-dom"
import Checkbox from "@mui/material/Checkbox"
import FormControlLabel from "@mui/material/FormControlLabel"
import ChannelIcon from "../../../../ui-essentials/src/components/ChannelIcon/ChannelIcon"
import {getAuthenticatorAppCopy} from "../authenticatorApp/copy"
import {messageLanguage} from "../i18n"
import {AuthenticatorAppIcon} from "../icons"
import {MessageChannel, SecondFactor, inChannelOrder, type KcContext} from "../KcContext"
import {consentNoticeFor} from "./consentPlacement"
import PhoneField from "./PhoneField"
import {FieldError, RequiredMark, optionLabel, type ProfileForm} from "./ProfileFields"

type Register = Extract<KcContext, {pageId: "register.ftl"}>

// The enrollment form's fields for the channel, as voter-enrollment reads them.
export const CHANNEL_FIELD = "sequent.otp-channel"
export const CONSENT_FIELD = "sequent.message-consent"
export const SECOND_FACTOR_FIELD = "sequent.second-factor"
// Numbers as the server stores them: E.164, with the "+".
const E164_PATTERN = "\\+[1-9][0-9]{6,14}"
const NO_REF = () => undefined
const NUMBER_FIELDS: Partial<Record<MessageChannel, string>> = {
    [MessageChannel.WhatsApp]: "sequent.whatsapp-number",
    [MessageChannel.Viber]: "sequent.viber-number",
}

/** Whether the flow asks the voter how to get codes: it then sends the channels it offers. */
export function asksForChannel(kcContext: Register): boolean {
    return (
        kcContext.messagingChannels !== undefined || kcContext.messagingChannelsByPost !== undefined
    )
}

/**
 * The channels the selected Post offers, in the ticket's order. Before a Post is chosen, or for one
 * the page has no list for, the channels Keycloak sent for the submitted Post.
 */
export function postChannels(kcContext: Register, post: string | undefined): MessageChannel[] {
    const byPost = kcContext.messagingChannelsByPost
    if (post !== undefined && post !== "" && byPost?.[post] !== undefined) {
        return inChannelOrder(byPost[post])
    }
    return inChannelOrder(kcContext.messagingChannels)
}

/** Every channel some Post offers: a Post that offers fewer says so. */
function eventChannels(kcContext: Register): MessageChannel[] {
    return inChannelOrder([
        ...Object.values(kcContext.messagingChannelsByPost ?? {}).flat(),
        ...(kcContext.messagingChannels ?? []),
    ])
}

// What the voter submitted, when Keycloak shows the form again with errors.
function submitted(kcContext: Register, field: string): string | undefined {
    return kcContext.messagingFormData?.[field]
}

/** One way to get codes: by a channel, or from the app, which confirms the address by Email. */
export type ChannelOption = {
    id: MessageChannel | SecondFactor.AuthenticatorApp
    channel: MessageChannel
    secondFactor: SecondFactor
}

/**
 * The options for the Post's channels: codes by each channel, when the flow offers codes by message
 * (as it does without a list), then the app, when the flow offers it and the Post offers Email.
 */
export function channelOptions(kcContext: Register, channels: MessageChannel[]): ChannelOption[] {
    const factors = kcContext.messagingSecondFactors
    const byMessage =
        factors === undefined || factors.includes(SecondFactor.MessageCode)
            ? channels.map((channel) => ({
                  id: channel,
                  channel,
                  secondFactor: SecondFactor.MessageCode,
              }))
            : []
    const app =
        factors?.includes(SecondFactor.AuthenticatorApp) === true &&
        channels.includes(MessageChannel.Email)
            ? [
                  {
                      id: SecondFactor.AuthenticatorApp,
                      channel: MessageChannel.Email,
                      secondFactor: SecondFactor.AuthenticatorApp,
                  } as const,
              ]
            : []
    return [...byMessage, ...app]
}

export type ChannelChoiceState = {
    post: string | undefined
    channels: MessageChannel[]
    options: ChannelOption[]
    // The chosen option, or the only one there is.
    current: ChannelOption | undefined
    select: (id: ChannelOption["id"]) => void
}

/** The voter's choice, which the page reads too: Email, by message or for the app, needs the address. */
export function useChannelChoice(form: ProfileForm): ChannelChoiceState {
    const {kcContext} = form
    const postAttribute = kcContext.messagingPostAttribute
    const post = postAttribute === undefined ? undefined : form.values[postAttribute]?.[0]
    const channels = postChannels(kcContext, post)
    const options = channelOptions(kcContext, channels)
    const [selected, select] = useState<string | undefined>(() =>
        submitted(kcContext, SECOND_FACTOR_FIELD) === SecondFactor.AuthenticatorApp
            ? SecondFactor.AuthenticatorApp
            : submitted(kcContext, CHANNEL_FIELD)
    )
    // An option the new Post doesn't offer is no longer chosen.
    const current =
        options.find((option) => option.id === selected) ??
        (options.length === 1 ? options[0] : undefined)
    return {post, channels, options, current, select}
}

/**
 * "Get codes and updates by": one channel per voter, from the channels the voter's Post offers.
 * The list follows the Post field. Only the chosen channel's number and consent are on the form,
 * so nothing typed for another channel is ever sent. There is no notification preference: codes
 * and notices go to the one channel.
 *
 * consentSlot: an element of the same form, before its submit button, where Email's consent moves
 * with its approved notice when the page opts in (see consentPlacement). Without one, it never
 * moves.
 */
export default function ChannelChoice(props: {
    form: ProfileForm
    choice: ChannelChoiceState
    consentSlot?: HTMLElement | null
    freshConsentAfterChannelChange?: boolean
}) {
    const {form, choice, consentSlot, freshConsentAfterChannelChange = false} = props
    const {kcContext, i18n} = form
    const {msg, msgStr} = i18n
    const {messagesPerField} = kcContext
    const {post, channels, options, select} = choice
    const postAttribute = kcContext.messagingPostAttribute
    // Email for the app is the same channel as Email by message, with the same consent.
    const current = choice.current?.channel
    const app = getAuthenticatorAppCopy(i18n.currentLanguage.languageTag)
    const appChosen = choice.current?.secondFactor === SecondFactor.AuthenticatorApp
    // Error rendering can restore the consent once, but never after changing channel.
    const [channelHistory, setChannelHistory] = useState({current, changed: false})
    if (freshConsentAfterChannelChange && current !== channelHistory.current) {
        setChannelHistory({current, changed: true})
    }
    const postDefinition =
        postAttribute === undefined
            ? undefined
            : form.attributes.find((attribute) => attribute.name === postAttribute)
    const postName =
        post === undefined || post === ""
            ? undefined
            : postDefinition === undefined
              ? post
              : optionLabel(postDefinition, post, i18n)
    const fewer = postName !== undefined && channels.length < eventChannels(kcContext).length
    const channelInvalid = messagesPerField.existsError(CHANNEL_FIELD)
    const organization = kcContext.messagingOrganization ?? kcContext.realm.displayName ?? ""
    const label = (channel: MessageChannel) => msgStr(`messageChannel.${channel}`)

    return (
        <div id="messaging-channel-choice">
            <span
                id="channel-choice-label"
                className="auth-field-label"
                lang={messageLanguage(kcContext, i18n, "messaging.channelChoice.label")}
            >
                {msg("messaging.channelChoice.label")}
                <RequiredMark />
            </span>
            {fewer && (
                <div
                    id="channel-choice-help"
                    className="auth-helper"
                    lang={messageLanguage(kcContext, i18n, "messaging.channelChoice.help")}
                >
                    {msg("messaging.channelChoice.help", postName ?? "")}
                </div>
            )}
            <div
                role="radiogroup"
                className="auth-channel-choice"
                aria-labelledby="channel-choice-label"
                aria-describedby={
                    [fewer && "channel-choice-help", channelInvalid && "input-error-otp-channel"]
                        .filter(Boolean)
                        .join(" ") || undefined
                }
                aria-invalid={channelInvalid || undefined}
                aria-required="true"
            >
                {options.map((option) => (
                    <label key={option.id} className="auth-channel-option">
                        <input
                            type="radio"
                            id={`otp-channel-${option.id}`}
                            name={CHANNEL_FIELD}
                            value={option.channel}
                            checked={choice.current?.id === option.id}
                            required
                            aria-describedby={
                                appChosen && option.secondFactor === SecondFactor.AuthenticatorApp
                                    ? "authenticator-app-help"
                                    : undefined
                            }
                            onChange={() => select(option.id)}
                        />
                        {option.secondFactor === SecondFactor.AuthenticatorApp ? (
                            <>
                                <AuthenticatorAppIcon />
                                <span lang={app.languageTag}>{app.option}</span>
                            </>
                        ) : (
                            <>
                                <ChannelIcon channel={option.channel} />
                                <span>{label(option.channel)}</span>
                            </>
                        )}
                    </label>
                ))}
            </div>
            {channelInvalid && (
                <FieldError
                    id="input-error-otp-channel"
                    html={messagesPerField.get(CHANNEL_FIELD)}
                />
            )}
            {appChosen && (
                <div
                    id="authenticator-app-help"
                    className="auth-helper after"
                    lang={app.languageTag}
                >
                    {app.optionHelp}
                </div>
            )}
            {kcContext.messagingSecondFactors !== undefined && choice.current !== undefined && (
                <input
                    type="hidden"
                    name={SECOND_FACTOR_FIELD}
                    value={choice.current.secondFactor}
                />
            )}
            {current !== undefined && (
                <ChannelDetails
                    key={current}
                    form={form}
                    channel={current}
                    organization={organization}
                    consentSlot={consentSlot ?? null}
                    restoreSubmittedConsent={
                        !freshConsentAfterChannelChange || !channelHistory.changed
                    }
                />
            )}
        </div>
    )
}

/**
 * The chosen channel's number, its Messenger help and the consent that names it. Keyed by the
 * channel, so another channel starts with the consent unchecked, wherever it is shown.
 */
function ChannelDetails(props: {
    form: ProfileForm
    channel: MessageChannel
    organization: string
    consentSlot: HTMLElement | null
    restoreSubmittedConsent: boolean
}) {
    const {form, channel, organization, consentSlot, restoreSubmittedConsent} = props
    const {kcContext, i18n} = form
    const {msg, msgStr} = i18n
    const {messagesPerField} = kcContext
    const numberField = NUMBER_FIELDS[channel]
    const numberInvalid = numberField !== undefined && messagesPerField.existsError(numberField)
    const consentInvalid = messagesPerField.existsError(CONSENT_FIELD)
    const consentVersion = kcContext.messagingConsentVersion ?? ""
    const consentValue = `${consentVersion}:${channel}`
    const [consent, setConsent] = useState(
        () => restoreSubmittedConsent && submitted(kcContext, CONSENT_FIELD) === consentValue
    )
    const channelLabel = msgStr(`messageChannel.${channel}`)
    const effectiveConsentLabel = msgStr("messaging.consent", organization, channelLabel)
    // Moves only into a slot the form has, and only with an approved notice for this channel.
    const notice =
        consentSlot === null
            ? undefined
            : consentNoticeFor(
                  kcContext,
                  i18n.currentLanguage.languageTag,
                  channel,
                  effectiveConsentLabel
              )
    const consentDescription =
        [
            notice !== undefined && "message-consent-notice",
            consentInvalid && "input-error-message-consent",
        ]
            .filter(Boolean)
            .join(" ") || undefined
    // The same field either way: one name, value, state, requirement and error.
    const consentField = (
        <div
            className="auth-channel-consent"
            data-consent-placement={notice === undefined ? "inline" : "before-submit"}
        >
            <FormControlLabel
                lang={messageLanguage(kcContext, i18n, "messaging.consent")}
                label={effectiveConsentLabel}
                control={
                    <Checkbox
                        id={`message-consent-${channel}`}
                        name={CONSENT_FIELD}
                        value={consentValue}
                        checked={consent}
                        onChange={(event) => setConsent(event.target.checked)}
                        slotProps={{
                            input: {
                                required: true,
                                "aria-invalid": consentInvalid || undefined,
                                "aria-describedby": consentDescription,
                            },
                        }}
                    />
                }
            />
            {consentInvalid && (
                <FieldError
                    id="input-error-message-consent"
                    html={messagesPerField.get(CONSENT_FIELD)}
                />
            )}
        </div>
    )
    return (
        <div className="auth-channel-details" data-messaging-for={channel}>
            {numberField !== undefined && (
                <div>
                    <label htmlFor={numberField} className="auth-field-label">
                        {msg(
                            channel === MessageChannel.WhatsApp
                                ? "messaging.number.WHATSAPP"
                                : "messaging.number.VIBER"
                        )}
                        <RequiredMark />
                    </label>
                    {/* The same prefix selector and E.164 value as the SMS number. */}
                    <PhoneField
                        id={numberField}
                        resources={kcContext.url.resourcesPath}
                        defaultValue={submitted(kcContext, numberField) ?? ""}
                        pattern={E164_PATTERN}
                        required
                        readOnly={false}
                        disabled={false}
                        invalid={numberInvalid}
                        describedBy={[
                            `${numberField}-help`,
                            numberInvalid && `input-error-${numberField}`,
                        ]
                            .filter(Boolean)
                            .join(" ")}
                        inputRef={NO_REF}
                        // The profile's phone, if any, posts the form's country.
                        postCountry={false}
                    />
                    {numberInvalid && (
                        <FieldError
                            id={`input-error-${numberField}`}
                            html={messagesPerField.get(numberField)}
                        />
                    )}
                    <div
                        id={`${numberField}-help`}
                        className="auth-helper after"
                        lang={messageLanguage(kcContext, i18n, "messaging.number.help")}
                    >
                        {msg("messaging.number.help", organization)}
                    </div>
                </div>
            )}
            {channel === MessageChannel.Messenger && kcContext.messagingPage !== undefined && (
                <div
                    id="messenger-connect-help"
                    className="auth-helper"
                    lang={messageLanguage(kcContext, i18n, "messageOtp.messenger.connectHelp")}
                >
                    <strong>{msg("messageOtp.messenger.connect")}</strong>{" "}
                    {msg("messageOtp.messenger.connectHelp", kcContext.messagingPage)}
                </div>
            )}
            {notice === undefined || consentSlot === null
                ? consentField
                : createPortal(consentField, consentSlot)}
        </div>
    )
}
