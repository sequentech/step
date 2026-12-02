// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider} from "react-admin"
import {i18n} from "@sequentech/ui-core"
import {theme} from "@sequentech/ui-essentials"
import type {IMiruCcsServer, IMiruSignature, IMiruTransmissionPackageData} from "@/types/miru"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import {storyFetch} from "@/__stories__/storyNetwork"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS, areaRecords, eventRecord} from "@/__stories__/fixtures"
import {
    TallyStoryContext,
    resultsEvent,
    tallyData,
    tallyExecution,
    tallySession,
} from "@/resources/Tally/__stories__/TallyFixture"
import {
    AREA_TRUSTEES_ANNOTATION,
    ER_FILE_SHA256,
    MANUAL_KEY_SHA256,
    MANUAL_SERVER,
    MIRU_SERVERS,
    SBEI_USERS_ANNOTATION,
    miruDocuments,
    miruPackage,
    miruTallyAnnotations,
} from "./__stories__/MiruFixture"
import {startedTask} from "./tally/__stories__/DownloadFixture"
import {MiruExportWizard} from "./MiruExportWizard"
import {SigningProvider} from "./signing/SigningProvider"
import {CODE, JOSE, MARIA, REQUEST_ID, fakeApi, makePanel} from "./signing/__stories__/fixtures"
import type {ISigningPanelData} from "@/lib/signing/api"
import {SigningAction, SigningRequestStatus} from "@/lib/signing/types"
import {
    EStoryPermissions,
    EStoryWorkflow,
    readStoryGlobals,
    useStoryGlobals,
} from "../../../ui-essentials/.storybook/globals"

const SIGNATURE_ID = "d0c00000-0000-4000-8000-000000000070"
const UPLOAD_URL = "https://s3.admin-story.invalid/uploads/signature"
const TASK_ID = "7a5c0000-0000-4000-8000-000000000002"
const MIRU_ROLES = ["miru-create", "miru-download", "miru-send", "miru-sign"]

interface Scenario {
    /** SBEI members who signed the current package. */
    signed: string[]
    /** Destination servers the current package reached. */
    sentTo: string[]
    /** Explicit roles instead of the permissions global's group. */
    roles?: string[]
    /** What the send, regenerate and upload services do. */
    service: "success" | "failure"
    onBack: (data: IMiruTransmissionPackageData | null) => void
    /** Whether the transmit-results rule needs signatures now (read with signing-rules-read). */
    transmitRuleRequired?: boolean
    /** The transmit-results rule needs signatures: the package's request is in this state. */
    signingRequest?:
        | SigningRequestStatus.Waiting
        | SigningRequestStatus.Executed
        | SigningRequestStatus.Cancelled
    /** The package's destinations, instead of the three network servers. */
    servers?: IMiruCcsServer[]
    /** The signatures the area needs, instead of two. */
    threshold?: number
    /** A package generated before the files' hashes were stored. */
    withoutHashes?: boolean
    /** The current document's signatures, instead of one complete entry per `signed`. */
    signatures?: IMiruSignature[]
    /** The live area's SBEI roster annotation, instead of the three SBEIs; null stores none. */
    liveRoster?: string | null
    /** The live area's read fails (unavailable or denied), with no roster at hand. */
    liveAreaFails?: boolean
    /** The older generation, with these signatures, is listed after the current one. */
    olderDocumentLast?: IMiruSignature[]
    /**
     * The tally snapshot's area annotations, serialized as GetTallyData returns them,
     * instead of the fixture's roster-less "{}".
     */
    snapshotAreaAnnotations?: string
}

/** The transmit-results rule asks for two signatures. */
const REQUIRED = 2
const SIGNING_REQUEST = {id: REQUEST_ID, code: CODE, required: REQUIRED}

const packageOf = ({
    signed,
    sentTo,
    signingRequest,
    servers,
    threshold,
    withoutHashes,
    signatures,
    olderDocumentLast,
}: Scenario) => {
    const [older, current] = miruDocuments(signed, sentTo).map((document) =>
        withoutHashes ? {...document, sha256: undefined} : document
    )
    const newest = signatures ? {...current, signatures} : current
    return miruPackage({
        documents: olderDocumentLast
            ? [newest, {...older, signatures: olderDocumentLast}]
            : [older, newest],
        signing_request: signingRequest ? SIGNING_REQUEST : undefined,
        ...(servers ? {servers} : {}),
        ...(threshold === undefined ? {} : {threshold}),
    })
}

/** The transmission request as the signing panel shows it. */
const transmissionPanel = async (status: SigningRequestStatus): Promise<ISigningPanelData> => {
    const eml = new TextEncoder().encode("%PDF-1.7 synthetic election returns")
    const digest = await crypto.subtle.digest("SHA-256", eml)
    const emlSha256 = Array.from(new Uint8Array(digest), (b) =>
        b.toString(16).padStart(2, "0")
    ).join("")
    const signed = status === SigningRequestStatus.Executed ? [MARIA, JOSE] : [MARIA]
    const panel = await makePanel({
        action: SigningAction.TransmitResults,
        status,
        required: REQUIRED,
        signed,
        subject: {
            tally_session_id: STORY_IDS.tallySession,
            package_sha256: "c0a8b41e".padEnd(64, "0"),
            eml_sha256: emlSha256,
            destinations: ["ccs-east", "ccs-north", "ccs-south"],
        },
    })
    return {
        ...panel,
        request: {...panel.request, document_sha256: emlSha256},
        document_url: "https://documents.admin-story.invalid/er.xml",
        document_name: "er_tx-0002.xml",
    }
}

let signingApi: ReturnType<typeof fakeApi>

let boundary: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>
let uploads: ReturnType<typeof storyFetch>

/** The tally data, with the north area's snapshot annotations replaced when given. */
function snapshotOf(annotations?: string) {
    const tally = tallyData()
    if (annotations === undefined) {
        return tally
    }
    return {
        ...tally,
        sequent_backend_area: tally.sequent_backend_area.map((area) =>
            area.id === STORY_IDS.area ? {...area, annotations} : area
        ),
    }
}

/** The live areas: north with its SBEI roster, and south. */
function liveAreas({liveRoster}: Scenario) {
    const [north, south] = areaRecords()
    const roster =
        liveRoster === undefined
            ? AREA_TRUSTEES_ANNOTATION
            : liveRoster === null
              ? {}
              : {"miru:area-trustee-users": liveRoster}
    return [{...north, annotations: roster}, south]
}

function Fixture(scenario: Scenario) {
    const {roles, onBack, snapshotAreaAnnotations} = scenario
    const {permissions} = useStoryGlobals()
    const selected = packageOf(scenario)
    return (
        <AdminStoryProvider
            boundary={boundary}
            dataProvider={data.provider}
            role={permissions}
            roles={roles}
        >
            <TallyStoryContext
                data={snapshotOf(snapshotAreaAnnotations)}
                selectedTallySessionData={selected}
                onSetSelectedTallySessionData={onBack}
            >
                <RecordContextProvider
                    value={eventRecord(EStoryWorkflow.RESULTS, {
                        annotations: SBEI_USERS_ANNOTATION,
                    })}
                >
                    <SigningProvider api={signingApi}>
                        <MiruExportWizard />
                    </SigningProvider>
                </RecordContextProvider>
            </TallyStoryContext>
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Components/MiruExportWizard",
    component: MiruExportWizard,
    args: {signed: ["sbei-1"], sentTo: [], service: "success", onBack: fn()},
    argTypes: {
        service: {control: "inline-radio", options: ["success", "failure"]},
        roles: {table: {disable: true}},
        signatures: {table: {disable: true}},
        olderDocumentLast: {table: {disable: true}},
        onBack: {table: {disable: true}},
        servers: {table: {disable: true}},
    },
    globals: {workflow: EStoryWorkflow.RESULTS},
    beforeEach: async ({args}) => {
        const fail = () => {
            if (args.service === "failure") throw new Error("Synthetic Miru service unavailable")
        }
        const packageData = packageOf(args)
        signingApi = fakeApi(
            await transmissionPanel(args.signingRequest ?? SigningRequestStatus.Waiting)
        )
        data = resourceBoundary(
            {
                sequent_backend_tally_session: [
                    tallySession(EStoryWorkflow.RESULTS, {
                        annotations: miruTallyAnnotations([packageData]),
                    }),
                ],
                sequent_backend_tally_session_execution: [tallyExecution(EStoryWorkflow.RESULTS)],
                sequent_backend_results_event: [resultsEvent()],
                sequent_backend_area: liveAreas(args),
            },
            args.liveAreaFails ? {reads: {sequent_backend_area: "error"}} : {}
        )
        boundary = graphqlBoundary(
            {
                SendTransmissionPackage: () => {
                    fail()
                    return {data: {send_transmission_package: {id: STORY_IDS.tallySession}}}
                },
                CreateTransmissionPackage: () => {
                    fail()
                    return {
                        data: {
                            create_transmission_package: {
                                error_msg: null,
                                task_execution: startedTask(TASK_ID, "CREATE_TRANSMISSION_PACKAGE"),
                            },
                        },
                    }
                },
                GetUploadUrl: () => {
                    fail()
                    return {data: {get_upload_url: {url: UPLOAD_URL, document_id: SIGNATURE_ID}}}
                },
                UploadSignature: () => ({data: {upload_signature: {id: SIGNATURE_ID}}}),
                GetSigningRules: () => ({
                    data: {
                        sequent_backend_signing_rule: args.transmitRuleRequired
                            ? [
                                  {
                                      action: SigningAction.TransmitResults,
                                      requirement: "required",
                                      signatures: REQUIRED,
                                      requester_signing: "not-allowed",
                                      expires_minutes: 60,
                                      revision: 1,
                                      updated_by: "configuration-manager",
                                      updated_by_name: "Configuration Manager",
                                      updated_at: "2028-05-01T09:00:00Z",
                                  },
                              ]
                            : [],
                    },
                }),
                SigningGetRequest: async () => ({
                    data: {signingGetRequest: {panel: await signingApi.getRequest(REQUEST_ID)}},
                }),
            },
            // The signing actions are not in the stories' schema, as in the
            // Signatures tab's stories.
            {schema: !args.signingRequest}
        )
        uploads = storyFetch({[UPLOAD_URL]: () => ({status: 200})})
        await boundary.ready
    },
    render: (args, {globals}) => <Fixture key={JSON.stringify(globals)} {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const action = (key: string) => i18n.t(`tally.transmissionPackage.actions.${key}`)
/** The calls the wizard makes, besides reading its package's signing request. */
const mutations = () =>
    boundary.calls
        .map(({name}) => name)
        .filter((name) => !["SigningGetRequest", "GetSigningRules"].includes(name))
/** A notification is visible once its enter transition has ended. */
const notified = (text: string) =>
    waitFor(() => expect(within(document.body).getByText(text)).toBeVisible())

/** The wizard shows its package, with `signed` of the area's three SBEIs. */
async function loaded(canvasElement: HTMLElement, signed = 1) {
    const canvas = within(canvasElement)
    // The title reads the alias from the election row itself, whose presentation the
    // SQLite results keep as a JSON string, so the election shows as "-".
    await expect(
        await canvas.findByText(
            i18n.t("tally.transmissionPackage.title", {name: "North district", eventName: "-"})
        )
    ).toBeVisible()
    // The area has three SBEIs; the package needs two signatures.
    await canvas.findByText(
        i18n.t("tally.transmissionPackage.signatures.status", {signed, total: 3, minimum: 2}),
        {exact: false}
    )
    return canvas
}

async function confirm(canvasElement: HTMLElement, button: string, ok: string) {
    await userEvent.click(within(canvasElement).getByRole("button", {name: button}))
    const dialog = await within(document.body).findByRole("dialog")
    await waitFor(() => expect(dialog).toBeVisible())
    expect(boundary.calls.filter(({name}) => name !== "GetSigningRules")).toEqual([])
    await userEvent.click(within(dialog).getByRole("button", {name: ok}))
    await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
}

export const Populated: Story = {
    args: {signed: ["sbei-1"]},
    play: async ({canvasElement, globals}) => {
        const canvas = within(canvasElement)
        const {permissions} = readStoryGlobals(globals)
        await expect(
            await canvas.findByText(
                i18n.t("tally.transmissionPackage.destinationServers.status", {
                    signed: 0,
                    total: 3,
                })
            )
        ).toBeVisible()
        const admin = permissions === EStoryPermissions.ADMIN
        for (const name of ["send transmission package", "export election data"]) {
            expect(!!canvas.queryByRole("button", {name})).toBe(admin)
        }
        expect(!!canvas.queryByRole("button", {name: "regenerate transmission package"})).toBe(
            admin
        )
        expect(data.calls.filter(({method}) => method === "getOne").map(({args}) => args)).toEqual(
            expect.arrayContaining([
                ["sequent_backend_area", expect.objectContaining({id: STORY_IDS.area})],
                [
                    "sequent_backend_tally_session",
                    expect.objectContaining({id: STORY_IDS.tallySession}),
                ],
            ])
        )
    },
}

export const SendNeedsTheMinimumSignatures: Story = {
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeDisabled()
    },
}

export const SendAfterConfirmation: Story = {
    args: {signed: ["sbei-1", "sbei-2"]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await within(canvasElement).findByText(
            i18n.t("tally.transmissionPackage.signatures.status", {
                signed: 2,
                total: 3,
                minimum: 2,
            })
        )
        await confirm(canvasElement, "send transmission package", action("send.dialog.confirm"))
        await notified(i18n.t("miruExport.send.success"))
        expect(boundary.calls.filter(({name}) => name !== "GetSigningRules")).toEqual([
            {
                name: "SendTransmissionPackage",
                variables: {
                    electionId: STORY_IDS.election,
                    tallySessionId: STORY_IDS.tallySession,
                    areaId: STORY_IDS.area,
                },
                headers: {"x-hasura-role": "miru-send"},
            },
        ])
    },
}

export const SendFailureNotifies: Story = {
    args: {signed: ["sbei-1", "sbei-2"], service: "failure"},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await within(canvasElement).findByText(
            i18n.t("tally.transmissionPackage.signatures.status", {
                signed: 2,
                total: 3,
                minimum: 2,
            })
        )
        await confirm(canvasElement, "send transmission package", action("send.dialog.confirm"))
        await notified(i18n.t("miruExport.send.error").trim())
        expect(mutations()).toEqual(["SendTransmissionPackage"])
        await waitFor(() =>
            expect(
                within(canvasElement).getByRole("button", {name: "send transmission package"})
            ).toBeEnabled()
        )
    },
}

export const FullySentPackageCannotBeSentAgain: Story = {
    args: {signed: ["sbei-1", "sbei-2"], sentTo: ["ccs-north", "ccs-south", "ccs-east"]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(
                i18n.t("tally.transmissionPackage.destinationServers.status", {
                    signed: 3,
                    total: 3,
                })
            )
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeDisabled()
    },
}

export const RegenerateAfterConfirmation: Story = {
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement)
        await confirm(
            canvasElement,
            "regenerate transmission package",
            action("regenerate.dialog.confirm")
        )
        await notified(i18n.t("miruExport.create.success"))
        expect(boundary.calls.filter(({name}) => name !== "GetSigningRules")).toEqual([
            {
                name: "CreateTransmissionPackage",
                variables: {
                    electionEventId: EVENT_ID,
                    electionId: STORY_IDS.election,
                    tallySessionId: STORY_IDS.tallySession,
                    areaId: STORY_IDS.area,
                    force: true,
                },
                headers: {"x-hasura-role": "miru-create"},
            },
        ])
    },
}

export const RegenerateFailureNotifies: Story = {
    args: {service: "failure"},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement)
        await confirm(
            canvasElement,
            "regenerate transmission package",
            action("regenerate.dialog.confirm")
        )
        await notified(i18n.t("miruExport.create.error").trim())
        expect(mutations()).toEqual(["CreateTransmissionPackage"])
    },
}

/** The signature upload and the logs accordions start expanded, each an unnamed region. */
const signingRegions = {
    expectedFailure: {
        reason: "The expanded signature upload and logs accordions expose two regions without distinct names.",
        a11y: ["landmark-unique"],
    },
}

async function uploadSignature(canvasElement: HTMLElement) {
    const canvas = await loaded(canvasElement)
    await expect(canvas.getByText(i18n.t("tally.uploadTransmissionPackage"))).toBeVisible()
    const input = canvasElement.querySelector<HTMLInputElement>('input[type="file"]')
    if (!input) throw new Error("Missing signature file chooser")
    await userEvent.upload(
        input,
        new File(["synthetic-signature"], "signature.sig", {type: "application/octet-stream"})
    )
    return canvas
}

export const SbeiMemberSignsThePackage: Story = {
    parameters: signingRegions,
    args: {roles: MIRU_ROLES},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await uploadSignature(canvasElement)
        const dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.type(
            dialog.getByLabelText(action("sign.dialog.input.placeholder")),
            "sbei-secret"
        )
        await userEvent.click(dialog.getByRole("button", {name: action("sign.dialog.confirm")}))
        await notified("Signing Successful")
        expect(uploads.calls).toEqual([
            {
                method: "PUT",
                url: UPLOAD_URL,
                headers: {"content-type": "application/octet-stream"},
                body: "synthetic-signature",
            },
        ])
        expect(boundary.calls.filter(({name}) => name !== "GetSigningRules")).toEqual([
            {
                name: "GetUploadUrl",
                variables: {
                    name: "signature.sig",
                    media_type: "application/octet-stream",
                    size: 19,
                    is_public: false,
                    election_event_id: EVENT_ID,
                },
                headers: {"x-hasura-role": "document-upload"},
            },
            {
                name: "UploadSignature",
                variables: {
                    electionId: STORY_IDS.election,
                    tallySessionId: STORY_IDS.tallySession,
                    areaId: STORY_IDS.area,
                    documentId: SIGNATURE_ID,
                    password: "sbei-secret",
                },
                headers: {"x-hasura-role": "miru-sign"},
            },
        ])
        await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
    },
}

export const SigningWithoutPasswordUploadsNoSignature: Story = {
    parameters: signingRegions,
    args: {roles: MIRU_ROLES},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await uploadSignature(canvasElement)
        const dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.click(dialog.getByRole("button", {name: action("sign.dialog.confirm")}))
        await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
        expect(mutations()).toEqual(["GetUploadUrl"])
    },
}

export const UploadUrlFailureShowsAnError: Story = {
    parameters: signingRegions,
    args: {roles: MIRU_ROLES, service: "failure"},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = await uploadSignature(canvasElement)
        // The signature upload reuses the keys ceremony's backup error text.
        await expect(
            await canvas.findByText(i18n.t("keysGeneration.checkStep.errorUploading"))
        ).toBeVisible()
        expect(uploads.calls).toEqual([])
        expect(within(document.body).queryByRole("dialog")).toBeNull()
    },
}

export const MembersOfOtherAreasCannotSign: Story = {
    args: {roles: MIRU_ROLES},
    globals: {permissions: EStoryPermissions.TRUSTEE},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        // trustee1 is not an SBEI member of the north district.
        expect(canvas.queryByText(i18n.t("tally.uploadTransmissionPackage"))).toBeNull()
        expect(canvasElement.querySelector('input[type="file"]')).toBeNull()
    },
}

export const BackLeavesThePackage: Story = {
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement, args}) => {
        const canvas = await loaded(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: i18n.t("common.label.back")}))
        expect(args.onBack).toHaveBeenCalledTimes(1)
        expect(args.onBack).toHaveBeenCalledWith(null)
        expect(boundary.calls.filter(({name}) => name !== "GetSigningRules")).toEqual([])
    },
}

const signingTitle = () => i18n.t("signing.results.transmission.title")

export const SignaturesNeededReplaceTheCertificateUpload: Story = {
    args: {roles: MIRU_ROLES, signed: [], signingRequest: SigningRequestStatus.Waiting},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect((await canvas.findAllByText(signingTitle()))[0]).toBeVisible()
        await expect(
            canvas.getByText(i18n.t("signing.results.transmission.description", {n: REQUIRED}))
        ).toBeVisible()
        // The 2025 upload of a certificate file and its password is gone.
        expect(canvas.queryByText(i18n.t("tally.uploadTransmissionPackage"))).toBeNull()
        expect(canvasElement.querySelector('input[type="file"]')).toBeNull()
        await canvas.findByText(
            i18n.t("tally.transmissionPackage.signatures.status", {
                signed: 0,
                total: 3,
                minimum: REQUIRED,
            }),
            {exact: false}
        )
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeDisabled()
        await expect(canvas.getByText(i18n.t("signing.results.transmission.waiting"))).toBeVisible()

        // The panel of the package's request opens from the wizard.
        await userEvent.click(
            canvas.getByRole("button", {name: i18n.t("signing.results.openRequest")})
        )
        await waitFor(() => expect(signingApi.getRequest).toHaveBeenCalledWith(REQUEST_ID))
        await expect(await within(document.body).findByText(CODE)).toBeVisible()
        // Not signed yet: nothing to send from the panel.
        expect(
            within(document.body).queryByRole("button", {
                name: i18n.t("signing.results.sendTo", {count: 3}),
            })
        ).toBeNull()
        expect(mutations()).toEqual([])
    },
}

export const SignedPackageIsSentFromThePanel: Story = {
    args: {
        roles: MIRU_ROLES,
        signed: ["sbei-1", "sbei-2"],
        signingRequest: SigningRequestStatus.Executed,
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(i18n.t("signing.results.transmission.signed"))
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeEnabled()
        await userEvent.click(
            canvas.getByRole("button", {name: i18n.t("signing.results.openRequest")})
        )
        const send = await within(document.body).findByRole("button", {
            name: i18n.t("signing.results.sendTo", {count: 3}),
        })
        await userEvent.click(send)
        const dialog = await within(document.body).findByRole("dialog", {
            name: action("send.dialog.title"),
        })
        await userEvent.click(
            within(dialog).getByRole("button", {name: action("send.dialog.confirm")})
        )
        await notified(i18n.t("miruExport.send.success"))
        expect(mutations()).toEqual(["SendTransmissionPackage"])
    },
}

export const AnEndedRequestBringsBackTheCertificateUploadOnceTheRuleIsOff: Story = {
    parameters: signingRegions,
    args: {
        roles: [...MIRU_ROLES, "signing-rules-read"],
        signed: [],
        signingRequest: SigningRequestStatus.Cancelled,
        transmitRuleRequired: false,
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        // The package's request was cancelled and signatures are no longer
        // needed: the 2025 upload is offered again.
        await expect(
            await canvas.findByText(i18n.t("tally.uploadTransmissionPackage"))
        ).toBeVisible()
        expect(
            canvas.queryByRole("button", {name: i18n.t("signing.results.openRequest")})
        ).toBeNull()
        expect(canvas.queryByText(i18n.t("signing.results.transmission.ended"))).toBeNull()
    },
}

export const AnEndedRequestWhileSignaturesAreNeededAsksToRecreate: Story = {
    args: {
        roles: [...MIRU_ROLES, "signing-rules-read"],
        signed: [],
        signingRequest: SigningRequestStatus.Cancelled,
        transmitRuleRequired: true,
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(i18n.t("signing.results.transmission.ended"))
        ).toBeVisible()
        expect(canvas.queryByText(i18n.t("tally.uploadTransmissionPackage"))).toBeNull()
        expect(canvasElement.querySelector('input[type="file"]')).toBeNull()
    },
}

/** A package created before the rule was enabled must be created again to sign it. */
export const RequiredRuleWithoutARequestHidesTheLegacyUpload: Story = {
    args: {
        roles: [...MIRU_ROLES, "signing-rules-read"],
        signed: ["sbei-1", "sbei-2"],
        transmitRuleRequired: true,
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(i18n.t("signing.results.transmission.ended"))
        ).toBeVisible()
        expect(canvasElement.querySelector('input[type="file"]')).toBeNull()
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeDisabled()
        expect(mutations()).toEqual([])
        expect(boundary.calls).toEqual([
            {
                name: "GetSigningRules",
                variables: {electionEventId: EVENT_ID},
                headers: {"x-hasura-role": "signing-rules-read"},
            },
        ])
    },
}

/** A theme colour as the browser computes it. */
const rgb = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((start) => parseInt(hex.slice(start, start + 2), 16))
    return `rgb(${r}, ${g}, ${b})`
}

const destinations = (key: string, values?: Record<string, string | number>) =>
    i18n.t(`tally.transmissionPackage.destinationServers.${key}`, values)
const signaturesChip = (canvasElement: HTMLElement) =>
    within(canvasElement).findByTestId("signatures-status")

export const ErFileSha256UnderTheTitle: Story = {
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement)
        const line = within(canvasElement).getByTestId("er-file-sha256")
        await expect(line).toBeVisible()
        expect(line).toHaveTextContent(
            `${i18n.t("tally.transmissionPackage.erFileSha256")} ` +
                ER_FILE_SHA256.match(/.{8}/g)?.join(" ")
        )
    },
}

export const PackageWithoutHashesShowsNoSha256: Story = {
    args: {withoutHashes: true},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement)
        expect(within(canvasElement).queryByTestId("er-file-sha256")).toBeNull()
    },
}

export const ManualReceiptHasNoSend: Story = {
    parameters: {
        expectedFailure: {
            reason: "The expanded destinations and logs accordions expose two regions without distinct names.",
            a11y: ["landmark-unique"],
        },
    },
    args: {signed: ["sbei-1", "sbei-2"], servers: [MANUAL_SERVER]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText(destinations("manualReceipt"))).toBeVisible()
        expect(canvas.queryByRole("button", {name: "send transmission package"})).toBeNull()
        expect(
            canvas.queryByText(destinations("status", {signed: 0, total: 1}), {exact: false})
        ).toBeNull()
        await userEvent.click(canvas.getByText(destinations("title")))
        await expect(await canvas.findByText(destinations("handOver"))).toBeVisible()
        await expect(
            await canvas.findByText(
                destinations("sealedFor", {key: MANUAL_KEY_SHA256.slice(0, 16)})
            )
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "export election data"})).toBeVisible()
        expect(mutations()).toEqual([])
    },
}

export const MixedDestinationsKeepSend: Story = {
    args: {signed: ["sbei-1", "sbei-2"], servers: [MANUAL_SERVER, ...MIRU_SERVERS]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        // Only the network destinations are counted and sent to.
        await expect(
            await canvas.findByText(destinations("status", {signed: 0, total: 3}))
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "send transmission package"})).toBeEnabled()
    },
}

export const SignaturesChipBelowTheNeeded: Story = {
    args: {signed: ["sbei-1"]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement)
        const chip = await signaturesChip(canvasElement)
        expect(chip).toHaveTextContent(
            i18n.t("tally.transmissionPackage.signatures.status", {
                signed: 1,
                total: 3,
                minimum: 2,
            })
        )
        expect(chip.dataset.state).toBe("below-needed")
        expect(getComputedStyle(chip).backgroundColor).toBe(rgb(theme.palette.warning.main))
    },
}

export const SignaturesChipOnceTheNeededAreIn: Story = {
    args: {signed: ["sbei-1", "sbei-2"]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const chip = await signaturesChip(canvasElement)
        await waitFor(() =>
            expect(chip).toHaveTextContent(
                i18n.t("tally.transmissionPackage.signatures.status", {
                    signed: 2,
                    total: 3,
                    minimum: 2,
                })
            )
        )
        expect(chip.dataset.state).toBe("reached")
        expect(getComputedStyle(chip).backgroundColor).toBe(rgb(theme.palette.brandSuccess))
    },
}

export const SignaturesChipWithoutAMinimum: Story = {
    args: {signed: [], threshold: 0},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const chip = await signaturesChip(canvasElement)
        await waitFor(() =>
            expect(chip).toHaveTextContent(
                i18n.t("tally.transmissionPackage.signatures.statusNoMinimum", {
                    signed: 0,
                    total: 3,
                })
            )
        )
        expect(chip.dataset.state).toBe("reached")
    },
}

/** The page fits the screen: nothing scrolls sideways and Download stays in view. */
async function fitsTheScreen(canvasElement: HTMLElement) {
    const canvas = await loaded(canvasElement)
    const download = canvas.getByRole("button", {name: "export election data"})
    await expect(download).toBeVisible()
    const box = download.getBoundingClientRect()
    expect(box.right).toBeLessThanOrEqual(window.innerWidth)
    expect(document.documentElement.scrollWidth).toBeLessThanOrEqual(window.innerWidth)
    return canvas
}

export const PhoneLayout: Story = {
    args: {signed: ["sbei-1"], servers: [MANUAL_SERVER]},
    globals: {
        permissions: EStoryPermissions.ADMIN,
        viewport: {value: "iphone12", isRotated: false},
    },
    play: async ({canvasElement}) => {
        const canvas = await fitsTheScreen(canvasElement)
        // The title and the buttons stack.
        const title = canvas.getByText(
            i18n.t("tally.transmissionPackage.title", {name: "North district", eventName: "-"})
        )
        const download = canvas.getByRole("button", {name: "export election data"})
        expect(download.getBoundingClientRect().top).toBeGreaterThanOrEqual(
            title.getBoundingClientRect().bottom
        )
        // A section's chip wraps below its title.
        const chip = await signaturesChip(canvasElement)
        const sectionTitle = canvas.getByText(i18n.t("tally.transmissionPackage.signatures.title"))
        expect(chip.getBoundingClientRect().top).toBeGreaterThanOrEqual(
            sectionTitle.getBoundingClientRect().bottom
        )
        // Each log line shows its date above its entry, in one cell.
        const logLine = canvas.getByText("Transmission package created").closest("tr")
        if (!logLine) throw new Error("Missing log line")
        expect(logLine.querySelectorAll("th, td")).toHaveLength(1)
    },
}

export const TabletLayout: Story = {
    args: {signed: ["sbei-1"], servers: [MANUAL_SERVER]},
    globals: {permissions: EStoryPermissions.ADMIN, viewport: {value: "ipad10p", isRotated: false}},
    play: async ({canvasElement}) => {
        await fitsTheScreen(canvasElement)
        await expect(await signaturesChip(canvasElement)).toBeVisible()
    },
}

/** Real-looking synthetic signature material: base64 DER, as the signing upload stores it. */
const SYNTHETIC_PUB_KEY =
    "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEIncvQYyXXWk+rde84ASofRlw47zRqqA3pKbPu6zS7PfY92n5ZDaXFWC5/oGqKsCQVvgHgy8KkoeH3fr9awfDIg=="
const syntheticSignature = (seed: string) =>
    btoa(`synthetic-ecdsa-p256-sha256:${seed}:`.padEnd(70, "\u0001"))
const signedBy = (sbei: string): IMiruSignature => ({
    sbei_miru_id: sbei,
    pub_key: SYNTHETIC_PUB_KEY,
    signature: syntheticSignature(sbei),
})
/** sbei-1 and sbei-2 signed; sbei-3's upload left an entry without a signature. */
const TWO_OF_THREE: IMiruSignature[] = [
    signedBy("sbei-1"),
    signedBy("sbei-2"),
    {sbei_miru_id: "sbei-3", pub_key: SYNTHETIC_PUB_KEY, signature: ""},
]

/** The signatures table's member rows, by member. */
const memberRows = (canvasElement: HTMLElement) =>
    within(canvasElement)
        .queryAllByRole("row")
        .filter((row) => /^sbei-/.test(row.textContent ?? ""))
const memberSigned = (row: HTMLElement) => !!within(row).queryByTestId("DoneOutlineIcon")
const memberStates = (canvasElement: HTMLElement) =>
    Object.fromEntries(
        memberRows(canvasElement).map((row) => [
            within(row).getByRole("rowheader").textContent,
            memberSigned(row),
        ])
    )

/**
 * Opens the Signatures section by its own summary button, the one holding its status chip:
 * with a signing request, the request's section is titled "Signatures" too.
 */
async function openSignatures(canvasElement: HTMLElement) {
    const chip = await signaturesChip(canvasElement)
    const summary = within(canvasElement)
        .getAllByRole("button")
        .find((button) => button.contains(chip))
    if (!summary) throw new Error("The Signatures section has no summary button")
    await userEvent.click(summary)
    await waitFor(() => expect(summary).toHaveAttribute("aria-expanded", "true"))
}

/** sbei-1, sbei-2 and sbei-3 by whether they signed. */
const SIGNED_TWO_OF_THREE = {"sbei-1": true, "sbei-2": true, "sbei-3": false}

/** Waits for the wizard to have read the live area, before checking that no row shows. */
const areaRead = () =>
    waitFor(() =>
        expect(data.calls.map(({method, args}) => [method, args[0]])).toContainEqual([
            "getOne",
            "sequent_backend_area",
        ])
    )

// meta#15570: the tally's snapshot of the area keeps its annotations as a JSON
// string without the SBEI roster, so the table showed no SBEI at all although the
// package's signing request was executed. The rows come from the live area of the
// selected package; the signatures from its newest document.
export const SignaturesListTheLiveAreaSbeis: Story = {
    args: {
        roles: MIRU_ROLES,
        signed: [],
        signatures: TWO_OF_THREE,
        signingRequest: SigningRequestStatus.Executed,
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement, 2)
        await expect(
            await canvas.findByText(i18n.t("signing.results.transmission.signed"))
        ).toBeVisible()
        await openSignatures(canvasElement)
        await waitFor(() => expect(memberStates(canvasElement)).toEqual(SIGNED_TWO_OF_THREE))
        expect(mutations()).toEqual([])
    },
}

// The signing request's approvals are not package signatures: with none stored in
// the package, every SBEI is still pending.
export const AnExecutedRequestWithoutPackageSignaturesShowsNoneSigned: Story = {
    args: {roles: MIRU_ROLES, signed: [], signingRequest: SigningRequestStatus.Executed},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await loaded(canvasElement, 0)
        await openSignatures(canvasElement)
        await waitFor(() =>
            expect(memberStates(canvasElement)).toEqual({
                "sbei-1": false,
                "sbei-2": false,
                "sbei-3": false,
            })
        )
    },
}

// The signatures shown are the newest generation's, as the ER file's SHA-256 is,
// even when an older generation is listed after it.
export const SignaturesComeFromTheNewestDocument: Story = {
    args: {signed: [], signatures: TWO_OF_THREE, olderDocumentLast: [signedBy("sbei-3")]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await openSignatures(canvasElement)
        await waitFor(() => expect(memberStates(canvasElement)).toEqual(SIGNED_TWO_OF_THREE))
        expect(within(canvasElement).getByTestId("er-file-sha256")).toHaveTextContent(
            ER_FILE_SHA256.match(/.{8}/g)?.join(" ") ?? ""
        )
    },
}

// Only the area's own SBEIs are listed: a signature of another area's member is not shown.
export const SignaturesShowOnlyTheAreaRoster: Story = {
    args: {signed: [], signatures: [...TWO_OF_THREE, signedBy("sbei-south-9")]},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await openSignatures(canvasElement)
        await waitFor(() =>
            expect(Object.keys(memberStates(canvasElement))).toEqual(["sbei-1", "sbei-2", "sbei-3"])
        )
        expect(within(canvasElement).queryByText("sbei-south-9")).toBeNull()
    },
}

// The live area is the authority: once it says the roster is empty, the snapshot's
// roster does not bring rows back.
export const AnEmptyLiveRosterIsNotReplacedByTheSnapshot: Story = {
    args: {
        signed: [],
        signatures: TWO_OF_THREE,
        liveRoster: "[]",
        snapshotAreaAnnotations: JSON.stringify(AREA_TRUSTEES_ANNOTATION),
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await openSignatures(canvasElement)
        await areaRead()
        await waitFor(() => expect(memberRows(canvasElement)).toEqual([]))
    },
}

// When the live area cannot be read, the tally's snapshot of it does not stand
// in: no SBEI is listed rather than an outdated roster.
export const AnUnreadableLiveAreaListsNobody: Story = {
    args: {
        signed: [],
        signatures: TWO_OF_THREE,
        liveAreaFails: true,
        snapshotAreaAnnotations: JSON.stringify(AREA_TRUSTEES_ANNOTATION),
    },
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await openSignatures(canvasElement)
        await areaRead()
        await waitFor(() => expect(memberRows(canvasElement)).toEqual([]))
    },
}

// A malformed live roster lists nobody rather than guessing members.
export const AMalformedLiveRosterListsNobody: Story = {
    args: {signed: [], signatures: TWO_OF_THREE, liveRoster: "[not json"},
    globals: {permissions: EStoryPermissions.ADMIN},
    play: async ({canvasElement}) => {
        await openSignatures(canvasElement)
        await areaRead()
        await waitFor(() => expect(memberRows(canvasElement)).toEqual([]))
    },
}
