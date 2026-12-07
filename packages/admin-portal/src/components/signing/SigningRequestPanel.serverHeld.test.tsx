/**
 * @jest-environment jsdom
 * @jest-environment-options {"url":"http://localhost:3002/"}
 */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {createHash, webcrypto} from "node:crypto"
import {TextEncoder} from "node:util"
import {AuthContext} from "@/providers/AuthContextProvider"
import {
    ServerHeldSigningAvailability,
    SigningApiError,
    SigningApiErrorKind,
    validatePanel,
    type ISigningApi,
} from "@/lib/signing/api"
import {canonicalJson} from "@/lib/signing/request"
import {CertificateCheckId, SignerEligibility, SigningCompletionState} from "@/lib/signing/types"
import {
    SERVER_HELD_SIGNING_RESUME_KEY,
    ServerHeldSigningAttempt,
    type IServerHeldSigningResume,
} from "@/services/serverHeldSigningStepUp"
import {SigningRequestPanel} from "./SigningRequestPanel"

jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext(null),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => [tenantId]}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@/hooks/useZonedFormat", () => ({useZonedFormat: () => ({zone: "UTC"})}))
jest.mock("./ConfigurationAuthorizes", () => ({LIFECYCLE_SUBJECT_KEYS: []}))
jest.mock("./SigningDialog", () => ({
    ...jest.requireActual("./SigningDialog"),
    SigningDialog: () => <p>Legacy signing dialog</p>,
}))
jest.mock("./OperationalApprovalDialog", () => ({OperationalApprovalDialog: () => null}))
jest.mock("./format", () => ({
    ...jest.requireActual("./format"),
    useSigningFormat: () => ({time: String, dateTime: String}),
}))

const tenantId = "01000000-0000-4000-8000-000000000001"
const member = "02000000-0000-4000-8000-000000000002"
const requestId = "04000000-0000-4000-8000-000000000004"
const eventId = "05000000-0000-4000-8000-000000000005"
const sha256 = (text: string) => createHash("sha256").update(text).digest("hex")

const panelFor = (
    action: string,
    subject: Record<string, unknown> = {},
    signers: Array<Record<string, unknown>> = [
        {user_id: member, username: "member", display_name: "Member", signed_at: null},
    ]
) => {
    const payload = {
        domain: "step-signing/v1",
        request_id: requestId,
        tenant_id: tenantId,
        election_event_id: eventId,
        election_id: "06000000-0000-4000-8000-000000000006",
        action,
        code: "ABCD-1234",
        subject,
    }
    const canonical = canonicalJson(payload)
    return validatePanel({
        request: {
            ...payload,
            id: requestId,
            area_id: null,
            expires_at: null,
            status: "waiting",
            required: 2,
            canonical_payload: canonical,
            payload_sha256: sha256(canonical),
            document_sha256: (subject.document_sha256 as string | undefined) ?? null,
        },
        operational_signing_mode: "legacy-p12",
        rule: {requester_signing: "allowed"},
        count: signers.filter((signer) => signer.signed_at).length,
        signers,
        document_url: null,
    })
}

const closeVoting = panelFor("close-voting")
const report = panelFor("generate-reports", {document_sha256: "b".repeat(64)})
const signedBy = (signer: Record<string, unknown>) => [
    {user_id: member, username: "member", display_name: "Member", signed_at: null},
    {
        user_id: "03000000-0000-4000-8000-000000000003",
        username: "other",
        display_name: "Other",
        signed_at: "2026-11-30T05:00:00Z",
        certificate_subject: null,
        ...signer,
    },
]

beforeAll(() => {
    Object.defineProperty(window.crypto, "subtle", {configurable: true, value: webcrypto.subtle})
    Object.defineProperty(globalThis, "TextEncoder", {configurable: true, value: TextEncoder})
})

beforeEach(() => window.sessionStorage.clear())

interface ISetup {
    panel?: ReturnType<typeof panelFor>
    availability?: ServerHeldSigningAvailability
    fresh?: boolean
    approve?: () => Promise<unknown>
    resume?: IServerHeldSigningResume
}

function setup({
    panel = closeVoting,
    availability = ServerHeldSigningAvailability.Available,
    fresh = true,
    approve = async () => ({status: "waiting", count: 1, required: 2}),
    resume,
}: ISetup = {}) {
    const api = {
        getRequest: jest.fn(async () => panel),
        serverHeldSigning: jest.fn(async () => availability),
        approveServerHeld: jest.fn(approve),
    } as unknown as ISigningApi
    const auth = {
        userId: member,
        tenantId,
        isAuthenticated: true,
        isAuthorized: () => true,
        hasFreshServerHeldSigningStepUp: jest.fn(() => fresh),
        spendServerHeldSigningStepUp: jest.fn(() => true),
        reauthForServerHeldSigning: jest.fn(async () => {}),
    }
    render(
        <AuthContext.Provider value={auth as unknown as React.ContextType<typeof AuthContext>}>
            <SigningRequestPanel
                open
                autoSign={!!resume}
                serverHeldResume={resume}
                requestId={requestId}
                api={api}
                onClose={jest.fn()}
            />
        </AuthContext.Provider>
    )
    return {api, auth}
}

const resumeOf = (attempt: ServerHeldSigningAttempt): IServerHeldSigningResume => ({
    request_id: requestId,
    election_event_id: eventId,
    tenant_id: tenantId,
    user_id: member,
    payload_sha256: closeVoting.request.payload_sha256,
    attempt,
    saved_at: Date.now(),
})

const savedResume = () =>
    JSON.parse(window.sessionStorage.getItem(SERVER_HELD_SIGNING_RESUME_KEY) ?? "null")

const freshLogin = () =>
    new SigningApiError(SigningApiErrorKind.FreshLogin, "sign in again", {status: 400})

const openDialog = async () => {
    const sign = await screen.findByRole("button", {name: "signing.panel.sign"})
    await waitFor(() => expect((sign as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(sign)
}

const signInDialog = async () => {
    const dialog = await screen.findByRole("dialog", {name: "signing.dialog.title"})
    const sign = within(dialog).getByRole("button", {name: "signing.dialog.sign"})
    await waitFor(() => expect((sign as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(sign)
    return dialog
}

it("signs an action without a document with the server-held key, spending the sign-in", async () => {
    const {api, auth} = setup()
    await openDialog()
    const dialog = await signInDialog()
    await within(dialog).findByText("signing.dialog.signed.title")
    expect(api.approveServerHeld).toHaveBeenCalledWith(requestId)
    expect(auth.reauthForServerHeldSigning).not.toHaveBeenCalled()
    const spent = auth.spendServerHeldSigningStepUp.mock.invocationCallOrder[0]
    const signed = (api.approveServerHeld as jest.Mock).mock.invocationCallOrder[0]
    expect(spent).toBeLessThan(signed)
})

it("signs in again first, keeping the signature to resume", async () => {
    const {api, auth} = setup({fresh: false})
    await openDialog()
    await signInDialog()
    await waitFor(() =>
        expect(auth.reauthForServerHeldSigning).toHaveBeenCalledWith("http://localhost:3002/")
    )
    expect(api.approveServerHeld).not.toHaveBeenCalled()
    expect(savedResume()).toMatchObject({
        request_id: requestId,
        user_id: member,
        attempt: ServerHeldSigningAttempt.First,
    })
})

it("signs on return and signs in again once when the server finds the sign-in stale", async () => {
    const {api, auth} = setup({
        approve: async () => Promise.reject(freshLogin()),
        resume: resumeOf(ServerHeldSigningAttempt.First),
    })
    await waitFor(() => expect(auth.reauthForServerHeldSigning).toHaveBeenCalledTimes(1))
    expect(api.approveServerHeld).toHaveBeenCalledTimes(1)
    expect(savedResume()).toMatchObject({attempt: ServerHeldSigningAttempt.Retry})
})

it("stops after the second sign-in", async () => {
    const {api, auth} = setup({
        approve: async () => Promise.reject(freshLogin()),
        resume: resumeOf(ServerHeldSigningAttempt.Retry),
    })
    await screen.findByText("signing.serverHeld.freshLogin")
    expect(api.approveServerHeld).toHaveBeenCalledTimes(1)
    expect(auth.reauthForServerHeldSigning).not.toHaveBeenCalled()
    expect(savedResume()).toBeNull()
})

it("doesn't sign on return when the request changed meanwhile", async () => {
    const {api} = setup({
        resume: {...resumeOf(ServerHeldSigningAttempt.First), payload_sha256: "0".repeat(64)},
    })
    const dialog = await screen.findByRole("dialog", {name: "signing.dialog.title"})
    expect(within(dialog).getByText("signing.serverHeld.note")).toBeTruthy()
    expect(api.approveServerHeld).not.toHaveBeenCalled()
})

it.each([
    ["a report", report],
    [
        "a report another key signed",
        panelFor(
            "generate-reports",
            {document_sha256: "b".repeat(64)},
            signedBy({member_key_id: "07000000-0000-4000-8000-000000000007"})
        ),
    ],
    ["a transmission", panelFor("transmit-results", {eml_sha256: "c".repeat(64)})],
    [
        "a transmission a certificate signed",
        panelFor(
            "transmit-results",
            {eml_sha256: "c".repeat(64)},
            signedBy({certificate_subject: "CN=Other"})
        ),
    ],
])("signs %s by its hash once the signer confirms they checked it", async (_label, panel) => {
    const {api} = setup({panel})
    await openDialog()
    const dialog = await screen.findByRole("dialog", {name: "signing.dialog.title"})
    expect(within(dialog).getByText("signing.serverHeld.noteDocument")).toBeTruthy()
    const sign = within(dialog).getByRole("button", {name: "signing.dialog.sign"})
    await waitFor(() => expect(within(dialog).getByTestId("signing-document")).toBeTruthy())
    expect((sign as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(within(dialog).getByRole("checkbox"))
    await waitFor(() => expect((sign as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(sign)
    await within(dialog).findByText("signing.dialog.signed.title")
    expect(api.approveServerHeld).toHaveBeenCalledWith(requestId)
})

it("signs a confirmed document on return from the sign-in", async () => {
    const {api} = setup({
        panel: report,
        resume: {
            ...resumeOf(ServerHeldSigningAttempt.First),
            payload_sha256: report.request.payload_sha256,
        },
    })
    await waitFor(() => expect(api.approveServerHeld).toHaveBeenCalledWith(requestId))
})

it.each([
    [
        "a report a certificate signed",
        panelFor(
            "generate-reports",
            {document_sha256: "b".repeat(64)},
            signedBy({certificate_subject: "CN=Other"})
        ),
        ServerHeldSigningAvailability.Available,
    ],
    ["a server without the keys", closeVoting, ServerHeldSigningAvailability.NotConfigured],
    ["a report on a server without the keys", report, ServerHeldSigningAvailability.NotConfigured],
])("keeps the certificate file for %s", async (_label, panel, availability) => {
    const {api} = setup({panel, availability})
    await openDialog()
    expect(await screen.findByText("Legacy signing dialog")).toBeTruthy()
    expect(api.approveServerHeld).not.toHaveBeenCalled()
})

it.each([
    [
        "with the certificate its key was issued, for a document",
        panelFor(
            "generate-election-returns",
            {document_sha256: "b".repeat(64)},
            signedBy({
                member_key_id: "07000000-0000-4000-8000-000000000007",
                certificate_subject: "CN=Other, serialNumber=03000000-0000-4000-8000-000000000003",
                certificate_cn: "Other",
            })
        ),
        true,
    ],
    [
        "without one, for an action without a document",
        panelFor(
            "close-voting",
            {},
            signedBy({member_key_id: "07000000-0000-4000-8000-000000000007"})
        ),
        false,
    ],
])("shows who signed with a server-held key %s", async (_label, panel, withCertificate) => {
    setup({panel})
    await screen.findByText("Other")
    expect(screen.queryByText("signing.panel.certificate") !== null).toBe(withCertificate)
})

it.each([
    ["a disabled key", CertificateCheckId.NotRevoked, "signing.serverHeld.keyDisabled"],
    [
        "a signer outside the transmission configuration",
        CertificateCheckId.Registered,
        "signing.serverHeld.transmissionConfiguration",
    ],
    [
        "a member linked to no trustee",
        CertificateCheckId.TrustedIssuer,
        "signing.serverHeld.noTrustee",
    ],
])("says why the server refused %s", async (_label, check, message) => {
    setup({
        panel: panelFor("transmit-results", {eml_sha256: "c".repeat(64)}),
        approve: async () =>
            Promise.reject(
                new SigningApiError(SigningApiErrorKind.Refused, "refused", {status: 422, check})
            ),
    })
    await openDialog()
    const dialog = await screen.findByRole("dialog", {name: "signing.dialog.title"})
    await waitFor(() => expect(within(dialog).getByTestId("signing-document")).toBeTruthy())
    fireEvent.click(within(dialog).getByRole("checkbox"))
    const sign = within(dialog).getByRole("button", {name: "signing.dialog.sign"})
    await waitFor(() => expect((sign as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(sign)
    expect(await within(dialog).findByText(message)).toBeTruthy()
})

describe("a viewer who may not sign the request", () => {
    const chairperson = {
        user_id: "03000000-0000-4000-8000-000000000003",
        username: "sbei-canberra-1",
        display_name: "Chairperson",
        title: "Chairperson",
        signed_at: "2026-11-30T05:00:00Z",
        certificate_subject: null,
        member_key_id: "07000000-0000-4000-8000-000000000007",
    }
    const pollClerk = {
        user_id: "08000000-0000-4000-8000-000000000008",
        username: "sbei-canberra-2",
        display_name: "Poll Clerk",
        title: "Poll Clerk",
        signed_at: null,
        certificate_subject: null,
    }
    // The demo admin carries CANBERRA's label but no trustee: the server
    // leaves them out of the report's signers.
    const unlinkedAdmin = {
        ...panelFor("generate-reports", {document_sha256: "b".repeat(64)}, [
            chairperson,
            pollClerk,
        ]),
        viewer_eligibility: SignerEligibility.NoTrusteeLink,
        completion: {state: SigningCompletionState.CanComplete} as const,
    }

    it("sees it read-only, with the reason instead of a Sign button", async () => {
        setup({panel: unlinkedAdmin})
        await screen.findByText("signing.panel.ineligible.no-trustee-link")
        expect(screen.queryByRole("button", {name: "signing.panel.sign"})).toBeNull()
    })

    it("gets no Sign button even if listed among the signers", async () => {
        const listed = {
            ...unlinkedAdmin,
            signers: [
                ...unlinkedAdmin.signers,
                {
                    user_id: member,
                    username: "admin",
                    display_name: "Admin",
                    title: null,
                    signed_at: null,
                    certificate_subject: null,
                },
            ],
        }
        setup({panel: listed})
        await screen.findByText("signing.panel.ineligible.no-trustee-link")
        expect(screen.queryByRole("button", {name: "signing.panel.sign"})).toBeNull()
    })

    it("is told when too few people who may sign remain to complete it", async () => {
        setup({
            panel: {
                ...unlinkedAdmin,
                signers: [chairperson],
                completion: {
                    state: SigningCompletionState.CannotComplete,
                    needed: 1,
                    available: 0,
                },
            },
        })
        await screen.findByText("signing.panel.cannotComplete")
    })

    it("sees nothing more when they may sign it", async () => {
        setup({panel: {...closeVoting, viewer_eligibility: SignerEligibility.Eligible}})
        await screen.findByRole("button", {name: "signing.panel.sign"})
        expect(screen.queryByText(/signing.panel.ineligible/)).toBeNull()
        expect(screen.queryByText("signing.panel.cannotComplete")).toBeNull()
    })
})
