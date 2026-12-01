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
