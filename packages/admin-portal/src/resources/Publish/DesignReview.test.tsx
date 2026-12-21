/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {cleanup, fireEvent, render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import type {IDesignReview} from "@/queries/CheckBallotPublicationDesign"
import {DesignReview} from "./DesignReview"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
    }),
}))

afterEach(cleanup)

const signed = (approved: boolean, mismatches: string[] = []) => ({
    external_id: "ov-2028",
    revision: 4,
    manifest_sha256: "ab".repeat(32),
    approved,
    mismatches,
})

const review = (overrides: Partial<IDesignReview>): IDesignReview => ({
    ballot_publication_id: "publication",
    published: false,
    official_keys: false,
    signed: signed(true),
    ...overrides,
})

const show = (props: Partial<React.ComponentProps<typeof DesignReview>>) => {
    const onCheck = jest.fn()
    render(
        <DesignReview review={null} loading={false} failed={false} onCheck={onCheck} {...props} />
    )
    return onCheck
}

describe("DesignReview", () => {
    it("checks only when asked, and shows nothing before", () => {
        const onCheck = show({})
        expect(screen.queryByRole("alert")).not.toBeInTheDocument()
        fireEvent.click(screen.getByRole("button", {name: "publish.designReview.check"}))
        expect(onCheck).toHaveBeenCalledTimes(1)
    })

    it("can't be asked again while checking", () => {
        show({loading: true})
        expect(screen.getByRole("button", {name: "publish.designReview.check"})).toBeDisabled()
        expect(screen.getByLabelText("publish.designReview.checking")).toBeInTheDocument()
    })

    it("says when the check failed", () => {
        show({failed: true})
        expect(screen.getByText("publish.designReview.failed")).toBeInTheDocument()
    })

    it("shows an approved draft before keys as never for voting", () => {
        show({review: review({})})
        expect(screen.getByText("publish.designReview.approvedTitle")).toBeInTheDocument()
        expect(
            screen.getByText(/publish\.designReview\.approved \{"revision":4\}/)
        ).toBeInTheDocument()
        expect(screen.getByRole("status")).toHaveTextContent("publish.designReview.keysPending")
    })

    it("keeps an unpublished draft with official keys not for voting", () => {
        show({review: review({official_keys: true})})
        expect(screen.getByRole("status")).toHaveTextContent("publish.designReview.notPublished")
    })

    it("lists each problem of a design that is not the approved one", () => {
        show({
            review: review({
                published: true,
                official_keys: true,
                signed: signed(false, ["North differs", "a ballot with no EML"]),
            }),
        })
        expect(screen.getByText("publish.designReview.notApprovedTitle")).toBeInTheDocument()
        expect(screen.getByText("North differs")).toBeInTheDocument()
        expect(screen.getByText("a ballot with no EML")).toBeInTheDocument()
        // Published with official keys: no "not for voting" notice.
        expect(screen.queryByRole("status")).not.toBeInTheDocument()
    })

    it("says an event not from a signed package has no signed design", () => {
        show({review: review({signed: null})})
        expect(screen.getByText("publish.designReview.unsigned")).toBeInTheDocument()
    })
})

describe("DesignReview: Design Publish (never for voting)", () => {
    const published = {
        ballot_publication_id: "publication",
        design_published: true,
        for_voting: false,
        signing_request: null,
    }

    it("offers Design Publish only for an approved design, and calls it once", () => {
        const onDesignPublish = jest.fn()
        show({review: review({}), onDesignPublish})
        fireEvent.click(screen.getByRole("button", {name: "publish.designReview.designPublish"}))
        expect(onDesignPublish).toHaveBeenCalledTimes(1)
    })

    it("never offers it for a design that isn't approved, or without permission", () => {
        show({
            review: review({signed: signed(false, ["North differs"])}),
            onDesignPublish: jest.fn(),
        })
        expect(
            screen.queryByRole("button", {name: "publish.designReview.designPublish"})
        ).toBeNull()
        cleanup()
        show({review: review({})})
        expect(
            screen.queryByRole("button", {name: "publish.designReview.designPublish"})
        ).toBeNull()
    })

    it("can't be pressed twice while publishing the design", () => {
        show({review: review({}), onDesignPublish: jest.fn(), designPublishing: true})
        expect(
            screen.getByRole("button", {name: "publish.designReview.designPublish"})
        ).toBeDisabled()
    })

    it("says the design is published, not for voting, and offers it no more", () => {
        show({review: review({}), onDesignPublish: jest.fn(), designPublishResult: published})
        expect(screen.getByText("publish.designReview.designPublishedTitle")).toBeInTheDocument()
        expect(
            screen.queryByRole("button", {name: "publish.designReview.designPublish"})
        ).toBeNull()
        // Still not for voting: no keys yet.
        expect(screen.getByRole("status")).toHaveTextContent("publish.designReview.keysPending")
    })

    it("waits for the signatures Publish's rule requires", () => {
        show({
            review: review({}),
            onDesignPublish: jest.fn(),
            designPublishResult: {
                ...published,
                design_published: false,
                signing_request: {id: "request", code: "ABCD-1234", required: 2},
            },
        })
        expect(
            screen.getByText(/publish\.designReview\.designPublishWaiting .*"code":"ABCD-1234"/)
        ).toBeInTheDocument()
        expect(screen.queryByText("publish.designReview.designPublishedTitle")).toBeNull()
    })

    it("shows why Design Publish was refused", () => {
        show({
            review: review({}),
            onDesignPublish: jest.fn(),
            designPublishFailed: "refused: design-not-approved",
        })
        expect(screen.getByText("refused: design-not-approved")).toBeInTheDocument()
    })
})
