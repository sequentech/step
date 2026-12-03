// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {useParams} from "react-router-dom"
import type {Meta} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {normalizeBallotId, sampleBallotId} from "@sequentech/ui-core"
import {ScenarioId, type JsonObject} from "@sequentech/ui-test-kit/fixtures/scenarios"
import type {ScenarioSnapshot} from "@sequentech/ui-test-kit/fixtures/scenarios"
import {IDS} from "@sequentech/ui-test-kit/fixtures"
import ballotProof from "../../components/__stories__/ballotProof.json"
import {store} from "../../store/store"
import {clearAuditableBallot} from "../../store/auditableBallots/auditableBallotsSlice"
import {setConfirmationScreenData} from "../../store/castVotes/confirmationScreenDataSlice"
import ConfirmationScreen from "../../routes/ConfirmationScreen"
import AuditScreen from "../../routes/AuditScreen"
import {PortalChrome} from "../../components/PortalChrome"
import {PreviewScreen} from "../screens"
import {currentLocation, scenarioMeta, screenStory} from "./scenarioStories"

/**
 * The Ballot ID a preview shows (meta#15591). The Election Architect's Final Review frames
 * the embedded preview and the Admin Portal's preview casts a demo ballot in the portal;
 * neither reaches the ballot box, so they show a sample in the format of the ID it signs.
 */
export default {title: "Embedded voter preview/Ballot ID", ...scenarioMeta} satisfies Meta

const scenario = ScenarioId.SIMPLE_PLURALITY
const electionPath = `/tenant/${IDS.tenant}/event/${IDS.event}/election/${IDS.election}`

/** What `ballot_receipt.rs` writes: eight Crockford base32 characters in two groups. */
const REAL_FORMAT = /^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$/

/** A ballot box's receipt policy: every new event's, since pseudonymous ballots need it. */
const withSignedReceipts = (snapshot: ScenarioSnapshot): ScenarioSnapshot => {
    for (const style of snapshot.preview.ballot_styles)
        style.election_event_presentation = {
            ...(style.election_event_presentation as JsonObject),
            receipts: {policy: "signed-by-ballot-box"},
        }
    return snapshot
}

/** The Ballot ID as drawn: on the confirmation screen, or in review's ballot hash bar. */
const shownBallotId = async (canvasElement: HTMLElement): Promise<string> => {
    let text = ""
    await waitFor(() => {
        text =
            canvasElement
                .querySelector(".ballot-id-value, .hash-text")
                ?.textContent?.trim()
                .split(/\s+/)
                .pop() ?? ""
        expect(text).not.toBe("")
    })
    return text
}

/** The format of a Ballot ID the ballot box signed, read by sequent-core's own reader. */
const expectRealFormat = async (id: string) => {
    await expect(id).toMatch(REAL_FORMAT)
    await expect(normalizeBallotId(id)).toBe(id)
}

/** The Architect's Final Review: the embedded preview's confirmation screen. */
export const PreviewConfirmation = screenStory(scenario, PreviewScreen.CONFIRMATION, {
    chrome: true,
    snapshot: withSignedReceipts,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByRole("heading", {level: 1, name: "Your vote has been cast"})
        ).toBeVisible()
        await expectRealFormat(await shownBallotId(canvasElement))
    },
})

/** The Admin Portal's preview: the voter casts the demo ballot from review. */
export const PreviewCast = screenStory(scenario, PreviewScreen.REVIEW, {
    chrome: true,
    snapshot: withSignedReceipts,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByRole("heading", {level: 1, name: "Review your ballot"})
        ).toBeVisible()
        const atReview = await shownBallotId(canvasElement)
        await expectRealFormat(atReview)
        await userEvent.click(canvas.getByRole("button", {name: "Cast ballot"}))
        await waitFor(() =>
            expect(currentLocation(canvasElement)).toHaveTextContent(`${electionPath}/confirmation`)
        )
        // The story router keeps drawing review; what the confirmation screen will
        // show is what the cast left for it.
        await expect(store.getState().confirmationScreenData[IDS.election]?.ballotId).toBe(atReview)
    },
})

/**
 * Auditing the previewed ballot (meta#15606): the audit screen shows the same short Ballot
 * ID as review, the one the ballot verifier shows for the downloaded ballot.
 */
const previewReview = screenStory(scenario, PreviewScreen.REVIEW, {
    chrome: true,
    snapshot: withSignedReceipts,
})
const reviewRouter = previewReview.parameters!.router as {initialEntries: string[]}
export const PreviewAudit = {
    ...previewReview,
    parameters: {
        ...previewReview.parameters,
        router: {
            ...reviewRouter,
            path: "audit",
            action: undefined,
            initialEntries: [reviewRouter.initialEntries[0].replace(/review$/, "audit")],
        },
    },
    render: () => (
        <PortalChrome>
            <AuditScreen />
        </PortalChrome>
    ),
    play: async ({canvasElement}: {canvasElement: HTMLElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("button", {name: /download/i})
        const id = await shownBallotId(canvasElement)
        await expectRealFormat(id)
        const ballotHash = store.getState().auditableBallots[IDS.election]?.auditableBallot
            ?.ballot_hash as string
        await expect(id).toBe(sampleBallotId(ballotHash))
    },
}

/** Review, then audit, in one router: both show the same short Ballot ID. */
const ReviewOrAudit: React.FC = () =>
    useParams().screen === "audit" ? (
        <PortalChrome>
            <AuditScreen />
        </PortalChrome>
    ) : (
        <>{previewReview.render!({}, {} as never)}</>
    )
export const ReviewThenAudit = {
    ...previewReview,
    parameters: {
        ...previewReview.parameters,
        router: {...reviewRouter, path: ":screen"},
    },
    render: () => <ReviewOrAudit />,
    play: async ({canvasElement}: {canvasElement: HTMLElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByRole("heading", {level: 1, name: "Review your ballot"})
        const atReview = await shownBallotId(canvasElement)
        await expectRealFormat(atReview)
        await userEvent.click(canvas.getByRole("button", {name: "Audit ballot"}))
        const body = within(canvasElement.ownerDocument.body)
        await userEvent.click(
            await body.findByRole("button", {name: "Yes, discard my ballot to audit"})
        )
        await canvas.findByRole("button", {name: /download/i})
        await expect(await shownBallotId(canvasElement)).toBe(atReview)
    },
}

/** The same, left for walking through by hand: review, audit, then the downloaded ballot. */
export const ReviewThenAuditByHand = {...ReviewThenAudit, play: undefined}

/** Without receipts a real ballot is known by its hash, and so is a preview's. */
export const PreviewWithoutReceipts = screenStory(scenario, PreviewScreen.CONFIRMATION, {
    chrome: true,
    play: async ({canvasElement}) => {
        await expect(await shownBallotId(canvasElement)).toMatch(/^[0-9a-f]{64}$/)
    },
})

/**
 * A real cast, for comparison: the confirmation screen as the review screen leaves it after
 * the ballot box received and cast the ballot, with the Ballot ID that ballot box signed.
 */
const AfterARealCast: React.FC = () => {
    useState(() => {
        store.dispatch(clearAuditableBallot(IDS.election))
        store.dispatch(
            setConfirmationScreenData({
                electionId: IDS.election,
                confirmationScreenData: {ballotId: ballotProof.proof.ballot_id, isDemo: false},
            })
        )
        return true
    })
    return <ConfirmationScreen />
}

export const RealCastConfirmation = {
    ...screenStory(scenario, PreviewScreen.CONFIRMATION, {prepared: PreviewScreen.VOTE}),
    render: () => (
        <PortalChrome>
            <AfterARealCast />
        </PortalChrome>
    ),
    play: async ({canvasElement}: {canvasElement: HTMLElement}) => {
        const id = await shownBallotId(canvasElement)
        await expect(id).toBe(ballotProof.proof.ballot_id)
        await expectRealFormat(id)
    },
}
