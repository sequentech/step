// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
// ReportRequestLinks as a results document's button or tally menu item, and as
// the Reports list's one-line Signatures cell (variant "compact": a status chip,
// "Sign" for the latest pending request and a download icon for the latest
// signed PDF).
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {documentHandlers, documentUrl, recordDownloads} from "@/__stories__/downloads"
import type {RecordedDownload} from "@/__stories__/downloads"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import {STORY_IDS} from "@/__stories__/fixtures"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {fakeApi, makePanel, REQUEST_ID, CODE} from "@/components/signing/__stories__/fixtures"
import {SigningAction, SigningRequestStatus} from "@/lib/signing/types"
import {IPermissions} from "@/types/keycloak"
import {ReportRequestLinks} from "./ReportSigning"

const SIGNED_ID = "66666666-6666-4666-8666-666666666661"
const SIGNED_CODE = "XJH3-697N"
const RELEASED_DOC = "66666666-6666-4666-8666-666666666662"

interface Scenario {
    variant: "button" | "menu" | "compact"
    documentId: string
    status: SigningRequestStatus
    /** compact: signatures of the open pending request, or none. */
    pending: number | null
    /** compact: whether an earlier request has a released signed PDF. */
    signed: boolean
    /** compact: the signed-in user's roles. */
    roles: string[]
}
const request = (overrides: Record<string, unknown>) => ({
    request_id: REQUEST_ID,
    code: CODE,
    report_type: "ELECTORAL_RESULTS",
    election_id: STORY_IDS.election,
    area_id: null,
    report_id: null,
    results_event_id: null,
    tally_session_id: null,
    results_document_id: null,
    status: SigningRequestStatus.Waiting,
    signatures: 0,
    required: 2,
    ...overrides,
})
let api: ReturnType<typeof fakeApi>
let boundary: ReturnType<typeof graphqlBoundary>
let resources: ReturnType<typeof resourceBoundary>
let downloads: RecordedDownload[]
const meta = {
    title: "Admin/Reports/ReportRequestLinks",
    component: ReportRequestLinks,
    args: {
        variant: "button",
        documentId: "result-document",
        status: SigningRequestStatus.Waiting,
        pending: null,
        signed: false,
        roles: [IPermissions.SIGN_GENERATE_ELECTION_RETURNS],
    },
    beforeEach: async ({args}) => {
        resources = resourceBoundary({sequent_backend_election: [], sequent_backend_area: []})
        if (args.variant === "compact") {
            api = fakeApi(await makePanel({action: SigningAction.GenerateElectionReturns}))
            const requests = [
                ...(args.signed
                    ? [
                          request({
                              request_id: SIGNED_ID,
                              code: SIGNED_CODE,
                              status: SigningRequestStatus.Executed,
                              signatures: 2,
                              released_document_id: RELEASED_DOC,
                              released_at: "2028-05-12T10:30:00Z",
                          }),
                      ]
                    : []),
                ...(args.pending === null ? [] : [request({signatures: args.pending})]),
            ]
            boundary = graphqlBoundary({
                ...documentHandlers({[RELEASED_DOC]: {name: "signed.pdf"}}),
                GetHeldReportRequests: () => ({data: {signingHeldReportRequests: {requests}}}),
            })
            const recorder = recordDownloads()
            downloads = recorder.downloads
            return recorder.restore
        }
        api = fakeApi(
            await makePanel({action: SigningAction.GenerateElectionReturns, status: args.status})
        )
        boundary = graphqlBoundary({
            GetHeldReportRequests: () => ({
                data: {
                    signingHeldReportRequests: {
                        requests: [
                            {
                                request_id: REQUEST_ID,
                                code: CODE,
                                report_type: "ELECTORAL_RESULTS",
                                election_id: STORY_IDS.election,
                                area_id: null,
                                report_id: null,
                                results_event_id: "results",
                                tally_session_id: "tally",
                                results_document_id: "result-document",
                                status: args.status,
                            },
                        ],
                    },
                },
            }),
        })
    },
    render: ({variant, documentId, roles}) => (
        <AdminStoryProvider
            boundary={boundary}
            dataProvider={resources.provider}
            roles={roles}
            signingApi={api}
        >
            {variant === "compact" ? (
                <div data-testid="cell" style={{width: 280}}>
                    <ReportRequestLinks
                        electionEventId={EVENT_ID}
                        reportType="ELECTORAL_RESULTS"
                        variant="compact"
                        needs={2}
                    />
                </div>
            ) : (
                <ReportRequestLinks
                    electionEventId={EVENT_ID}
                    reportType="ELECTORAL_RESULTS"
                    resultsDocumentId={documentId}
                    variant={variant}
                />
            )}
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>
export const OpensTheWaitingReport: Story = {
    play: async ({canvasElement}) => {
        await userEvent.click(
            await within(canvasElement).findByRole("button", {
                name: i18n.t("signing.results.openRequest"),
            })
        )
        await waitFor(() => expect(api.getRequest).toHaveBeenCalledWith(REQUEST_ID))
        await expect(await within(document.body).findByTestId("signing-code")).toHaveTextContent(
            CODE
        )
    },
}
export const TallyMenuOpensTheMatchingDocument: Story = {
    args: {variant: "menu"},
    play: async ({canvasElement}) => {
        await userEvent.click(
            await within(canvasElement).findByRole("menuitem", {name: new RegExp(CODE)})
        )
        await waitFor(() => expect(api.getRequest).toHaveBeenCalledWith(REQUEST_ID))
    },
}
export const OtherResultDocumentsHaveNoLink: Story = {
    args: {documentId: "other-document"},
    play: async ({canvasElement}) => {
        await waitFor(() => expect(boundary.calls).toHaveLength(1))
        expect(within(canvasElement).queryAllByRole("button")).toEqual([])
    },
}
export const ReleasedReportsHaveNoWaitingLink: Story = {
    args: {status: SigningRequestStatus.Executed},
    play: async ({canvasElement}) => {
        await waitFor(() => expect(boundary.calls).toHaveLength(1))
        expect(within(canvasElement).queryAllByRole("button")).toEqual([])
    },
}

const t = (key: string, options?: Record<string, unknown>) => String(i18n.t(key, options))
/** One line: no taller than a small chip row. */
const expectOneLine = (canvasElement: HTMLElement) =>
    expect(
        within(canvasElement).getByTestId("cell").getBoundingClientRect().height
    ).toBeLessThanOrEqual(36)
const hoverTooltip = async (element: Element) => {
    await userEvent.hover(element)
    return within(document.body).findByRole("tooltip")
}

export const CompactNoRequest: Story = {
    args: {variant: "compact"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await waitFor(() => expect(boundary.calls.length).toBeGreaterThan(0))
        await expect(canvas.getByTestId("cell")).toHaveTextContent(
            t("signing.results.needs", {n: 2})
        )
        expect(canvas.queryAllByRole("button")).toEqual([])
        expectOneLine(canvasElement)
    },
}

export const CompactPendingNoSignatures: Story = {
    args: {variant: "compact", pending: 0},
    parameters: {widgets: ["CompactRequestActions", "RequestCodeTip"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const chip = await canvas.findByText(
            t("signing.results.awaitingChip", {signatures: 0, required: 2})
        )
        const tip = await hoverTooltip(chip)
        await expect(tip).toHaveTextContent(CODE)
        // The tooltip fades in: its copy button is visible once the transition ends.
        await waitFor(() =>
            expect(
                within(tip).getByRole("button", {name: t("signing.results.copyCode")})
            ).toBeVisible()
        )
        await userEvent.click(canvas.getByRole("button", {name: t("signing.results.sign")}))
        await waitFor(() => expect(api.getRequest).toHaveBeenCalledWith(REQUEST_ID))
        expectOneLine(canvasElement)
    },
}

export const CompactPendingOneOfTwo: Story = {
    args: {variant: "compact", pending: 1},
    parameters: {widgets: ["CompactRequestActions"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByText(t("signing.results.awaitingChip", {signatures: 1, required: 2}))
        expect(canvas.getByRole("button", {name: t("signing.results.sign")})).toBeVisible()
        expect(canvas.queryByRole("button", {name: t("signing.results.downloadSigned")})).toBeNull()
        expectOneLine(canvasElement)
    },
}

export const CompactSignedOnly: Story = {
    args: {variant: "compact", signed: true},
    parameters: {widgets: ["CompactRequestActions", "RequestCodeTip"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByText(t("signing.results.signed"))
        const download = canvas.getByRole("button", {name: t("signing.results.downloadSigned")})
        const tip = await hoverTooltip(download)
        await expect(tip).toHaveTextContent(t("signing.results.downloadSigned"))
        await expect(tip).toHaveTextContent(SIGNED_CODE)
        expect(canvas.queryByRole("button", {name: t("signing.results.sign")})).toBeNull()
        await userEvent.click(download)
        await waitFor(() =>
            expect(downloads).toEqual([{name: "signed.pdf", href: documentUrl(RELEASED_DOC)}])
        )
        expectOneLine(canvasElement)
    },
}

export const CompactPendingAndEarlierSigned: Story = {
    args: {variant: "compact", pending: 1, signed: true},
    parameters: {widgets: ["CompactRequestActions"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByText(t("signing.results.awaitingChip", {signatures: 1, required: 2}))
        expect(canvas.getByRole("button", {name: t("signing.results.sign")})).toBeVisible()
        expect(
            canvas.getByRole("button", {name: t("signing.results.downloadSigned")})
        ).toBeVisible()
        expectOneLine(canvasElement)
    },
}

export const CompactNoPermission: Story = {
    args: {variant: "compact", pending: 1, signed: true, roles: []},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByTestId("cell")).toHaveTextContent(
            t("signing.results.needs", {n: 2})
        )
        expect(canvas.queryAllByRole("button")).toEqual([])
    },
}
