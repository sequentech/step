/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import buildProfile from "@/lib/signing/localInitializeProfile.json"
import {PublishGenerate} from "./PublishGenerate"
import {PublishStatus} from "./EPublishStatus"
import {EPublishType} from "./EPublishType"

const mockCheckDesign = jest.fn()
const mockDesignPublish = jest.fn()
const mockPermissions = {canReadPublish: true, canWritePublish: true}

// The real review panel and build policy; only the server calls are fakes.
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useMutation: (query: string) => [
        query.includes("mutation CheckBallotPublicationDesign")
            ? mockCheckDesign
            : query.includes("mutation DesignPublishBallot")
              ? mockDesignPublish
              : jest.fn(),
        {},
    ],
}))
jest.mock("react-admin", () => ({
    Button: ({label, children, ...props}: {label: string; children?: React.ReactNode}) =>
        require("react").createElement("button", props, label, children),
    useNotify: () => jest.fn(),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))
jest.mock("@sequentech/ui-core", () =>
    jest.requireActual("../../../../ui-core/src/types/CoreTypes")
)
jest.mock("@/hooks/useZonedFormat", () => ({useEventZonedFormat: () => ({format: String})}))
jest.mock("@/resources/Tasks/ViewTask", () => ({ViewTask: () => null}))
jest.mock("@/resources/Tasks/useTasksPermissions", () => ({
    useTasksPermissions: () => ({canReadTasks: true}),
}))
jest.mock("@/lib/signing/localInitializeProfile.json", () => ({profile: "disabled"}))
jest.mock("./usePublishPermissions", () => ({
    usePublishPermissions: () => mockPermissions,
}))
jest.mock("./PublishActions", () => ({PublishActions: () => null}))
jest.mock("./PublishExport", () => ({__esModule: true, default: () => null}))
jest.mock("@/components/DiffView", () => ({DiffView: () => null}))

const approved = {
    ballot_publication_id: "publication",
    published: false,
    official_keys: false,
    signed: {
        external_id: "ov-2028",
        revision: 4,
        manifest_sha256: "ab".repeat(32),
        approved: true,
        mismatches: [],
    },
}
const channel = {} as never

const show = () =>
    render(
        <PublishGenerate
            ballotPublicationId="publication"
            data={{current: {}, previous: {}}}
            publishType={EPublishType.Event}
            readOnly={false}
            status={PublishStatus.Generated}
            changingStatus={false}
            onBack={jest.fn()}
            onPublish={jest.fn()}
            onGenerate={jest.fn()}
            electionEventId="event"
            fetchAllPublishChanges={jest.fn()}
            onPreview={jest.fn()}
            kioskModeEnabled={channel}
            onlineModeEnabled={channel}
            earlyVotingEnabled={channel}
            telephoneVotingEnabled={channel}
        />
    )

const ids = {variables: {ballotPublicationId: "publication", electionEventId: "event"}}
const check = () =>
    fireEvent.click(screen.getByRole("button", {name: "publish.designReview.check"}))
const designPublishButton = () =>
    screen.queryByRole("button", {name: "publish.designReview.designPublish"})

beforeEach(() => {
    mockCheckDesign.mockReset()
    mockDesignPublish.mockReset()
    mockPermissions.canWritePublish = true
    buildProfile.profile = "disabled"
})
afterEach(cleanup)

describe("PublishGenerate: Design Publish (never for voting)", () => {
    it("checks the draft's design, then design publishes this publication once", async () => {
        mockCheckDesign.mockResolvedValue({data: {check_ballot_publication_design: approved}})
        mockDesignPublish.mockResolvedValue({
            data: {
                design_publish_ballot: {
                    ballot_publication_id: "publication",
                    design_published: true,
                    for_voting: false,
                    signing_request: null,
                },
            },
        })
        show()
        check()
        expect(mockCheckDesign).toHaveBeenCalledWith(ids)
        await waitFor(() => expect(designPublishButton()).toBeInTheDocument())

        fireEvent.click(designPublishButton()!)
        expect(mockDesignPublish).toHaveBeenCalledWith(ids)
        expect(
            await screen.findByText("publish.designReview.designPublishedTitle")
        ).toBeInTheDocument()
        // Recorded: it isn't offered again.
        expect(designPublishButton()).toBeNull()
        expect(mockDesignPublish).toHaveBeenCalledTimes(1)
    })

    it("shows the server's refusal, and an empty answer as a failure", async () => {
        mockCheckDesign.mockResolvedValue({data: {check_ballot_publication_design: approved}})
        mockDesignPublish
            .mockRejectedValueOnce(new Error("Device signing for this request is unavailable."))
            .mockResolvedValueOnce({data: {design_publish_ballot: null}})
        show()
        check()
        await waitFor(() => expect(designPublishButton()).toBeInTheDocument())

        fireEvent.click(designPublishButton()!)
        expect(
            await screen.findByText("Device signing for this request is unavailable.")
        ).toBeInTheDocument()
        // Still not recorded: it may be tried again, and fails closed again.
        fireEvent.click(designPublishButton()!)
        expect(
            await screen.findByText("publish.designReview.designPublishFailed")
        ).toBeInTheDocument()
        expect(screen.queryByText("publish.designReview.designPublishedTitle")).toBeNull()
    })

    it("checking again clears the last Design Publish failure", async () => {
        mockCheckDesign.mockResolvedValue({data: {check_ballot_publication_design: approved}})
        mockDesignPublish.mockRejectedValue(new Error("refused"))
        show()
        check()
        await waitFor(() => expect(designPublishButton()).toBeInTheDocument())
        fireEvent.click(designPublishButton()!)
        expect(await screen.findByText("refused")).toBeInTheDocument()

        check()
        await waitFor(() => expect(screen.queryByText("refused")).toBeNull())
        expect(mockCheckDesign).toHaveBeenCalledTimes(2)
    })

    it("a failed or empty check offers nothing to design publish", async () => {
        mockCheckDesign
            .mockRejectedValueOnce(new Error("network"))
            .mockResolvedValueOnce({data: {check_ballot_publication_design: null}})
        show()
        check()
        expect(await screen.findByText("publish.designReview.failed")).toBeInTheDocument()
        check()
        await waitFor(() => expect(mockCheckDesign).toHaveBeenCalledTimes(2))
        expect(await screen.findByText("publish.designReview.failed")).toBeInTheDocument()
        expect(designPublishButton()).toBeNull()
        expect(mockDesignPublish).not.toHaveBeenCalled()
    })

    it("is read only without write permission and in the direct HSM build", async () => {
        mockCheckDesign.mockResolvedValue({data: {check_ballot_publication_design: approved}})
        for (const [canWrite, profile] of [
            [false, "disabled"],
            [true, "comelec-demo-direct-hsm"],
        ] as const) {
            mockPermissions.canWritePublish = canWrite
            buildProfile.profile = profile
            show()
            check()
            expect(
                await screen.findByText("publish.designReview.approvedTitle")
            ).toBeInTheDocument()
            expect(designPublishButton()).toBeNull()
            cleanup()
        }
        expect(mockDesignPublish).not.toHaveBeenCalled()
    })
})

describe("PublishGenerate: elections the event publication leaves out", () => {
    const madrid = {
        election_id: "33333333-3333-4333-8333-333333333331",
        election_name: "Madrid Post",
        reason: "keys-ceremony-missing",
    }
    const showSkipped = (ballotPublicationId: string) => (
        <PublishGenerate
            ballotPublicationId={ballotPublicationId}
            data={{current: {}, previous: {}}}
            publishType={EPublishType.Event}
            readOnly
            status={PublishStatus.Generated}
            changingStatus={false}
            onBack={jest.fn()}
            onPublish={jest.fn()}
            onGenerate={jest.fn()}
            electionEventId="event"
            fetchAllPublishChanges={jest.fn()}
            onPreview={jest.fn()}
            kioskModeEnabled={channel}
            onlineModeEnabled={channel}
            earlyVotingEnabled={channel}
            telephoneVotingEnabled={channel}
            skippedElections={[madrid]}
        />
    )

    it("lists them under the publication's own title until dismissed", () => {
        const view = render(showSkipped("publication"))
        expect(screen.getByText("publish.skippedElections.publicationTitle")).toBeInTheDocument()
        expect(screen.getByText("publish.skippedElections.keysCeremonyMissing")).toBeInTheDocument()
        expect(screen.queryByText("publish.skippedElections.title")).toBeNull()

        fireEvent.click(screen.getByRole("button", {name: "publish.skippedElections.dismiss"}))
        expect(screen.queryByText("publish.skippedElections.publicationTitle")).toBeNull()

        view.rerender(showSkipped("next-publication"))
        expect(screen.getByText("publish.skippedElections.publicationTitle")).toBeInTheDocument()
    })

    it("shows nothing when the publication leaves nothing out", () => {
        show()
        expect(screen.queryByText("publish.skippedElections.publicationTitle")).toBeNull()
    })
})
