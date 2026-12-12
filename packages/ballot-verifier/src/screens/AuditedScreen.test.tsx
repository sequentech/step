// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {MemoryRouter, Route, Routes} from "react-router-dom"
import {ThemeProvider} from "@mui/material"
import {theme} from "@sequentech/ui-essentials"
import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {
    auditedScenario,
    bucketAnswer,
    bucketUrlOf,
    ELECTION_ID,
    EVENT_ID,
    FakeNet,
    IAuditedScenario,
    KEYS,
    LOG_SERVER,
    LOG_URLS,
    NOW,
    receiptUrlOf,
    TestLog,
    TRACKING_ID,
    BALLOT_ID,
    WITNESSES,
} from "../fixtures/vitrine"
import {ballotStyle, firstCandidateChosen} from "../__mocks__/auditableBallots"
import {resetSequentCore, sequentCore} from "../__mocks__/sequentCore"
import {V43_ANSWER} from "../fixtures/vitrineV43"
import {IV3AuditedScenario, v3AuditedScenario} from "../fixtures/vitrineV3Log"
import {GlobalSettings, SettingsContext} from "../providers/SettingsContextProvider"
import {auditFragment, hexToBytes} from "../services/vitrine/auditQr"
import {AUDIT_ROUTE, AUDITED_ROUTE, publicConfigUrl} from "../services/vitrine/auditedBallot"
import type {IVitrineSdk} from "../services/vitrine/sdk"
import {AuditedScreen, AuditScanScreen} from "./AuditedScreen"
import type {IAuditedDeps} from "./hooks/useAuditedBallot"

// The key, and the values it is given: what the screen says, and with what.
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
        i18n: {language: "en"},
    }),
}))

// The ballot box's answer is checked by the real SDK on the v43 vectors in
// services/vitrine/ballotAudit.test.ts; here it says whether it verifies.
let trackingOk = true
const sdk: IVitrineSdk = {
    verify: {
        ...verify,
        verifyTrackingAnswer: () =>
            trackingOk
                ? ({ok: true, id: hexToBytes(BALLOT_ID)} as ReturnType<
                      typeof verify.verifyTrackingAnswer
                  >)
                : {ok: false, reason: "proof"},
    },
    pure,
}
// The real SDK, for the audits below that check the answer itself.
const realSdk: IVitrineSdk = {verify, pure}
let currentSdk: IVitrineSdk = sdk
const TENANT_ID = "7c1e5d0a-2b3f-4c4d-8e5f-6a7b8c9d0e1f"
const IDS = {tenantId: TENANT_ID, eventId: EVENT_ID, electionId: ELECTION_ID}
const PAGE = "/audit"
const OLD_PAGE = `/tenant/${TENANT_ID}/event/${EVENT_ID}/election/${ELECTION_ID}/audited`
const HASH = "42e75541f9c3129cf4294bfa5c67dbad77d9d31176e532517f30523023c02e2f"
const SEED = "12051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb5"
const STYLE = ballotStyle()
const SETTINGS: GlobalSettings = {
    DISABLE_AUTH: true,
    QUERY_POLL_INTERVAL_MS: 60000,
    DEFAULT_TENANT_ID: TENANT_ID,
    DEFAULT_EVENT_ID: EVENT_ID,
    ONLINE_VOTING_CLIENT_ID: "ballot-verifier",
    KEYCLOAK_URL: "https://keycloak.test/",
    HASURA_URL: "https://hub.test/v1/graphql",
    APP_VERSION: "test",
    APP_HASH: "test",
    PUBLIC_BUCKET_URL: "https://s3.test/public/",
    HUB_NAME: "h1",
    VOTING_PORTAL_URL: "https://vote.test",
}

const EVENTS = new TestLog(KEYS.events, KEYS.eventsNote, LOG_URLS.events)

let net: FakeNet

beforeAll(async () => {
    await verify.init()
})

beforeEach(() => {
    localStorage.clear()
    resetSequentCore()
    trackingOk = true
    currentSdk = sdk
    net = new FakeNet()
})

afterEach(() => {
    jest.restoreAllMocks()
})

/** The audited ballot's public part, as the locator answers it; with the
 * scenario's tracking answer when given. */
const publicPart = (tracking: IAuditedScenario["answer"] = V43_ANSWER) => ({
    version: 1,
    suite: 1,
    ballot_hash: HASH,
    hashable_ballot: JSON.stringify({contests: ["EQ"], config: STYLE.id}),
    ballot_style: STYLE,
    voter_signing_pk: null,
    tracking,
})

const located = (s: IAuditedScenario) =>
    JSON.stringify({
        data: {
            locate_ballot: {
                status: "found",
                ballot_id: TRACKING_ID,
                content: null,
                public_part: publicPart(s.answer),
            },
        },
    })

/** What sequent-core answers: the hash, and the ballot the seed opens. */
const recordOpening = (opens = true) => {
    sequentCore.hash_hashable_ballot_js.mockImplementation(() => HASH)
    sequentCore.open_hashable_ballot_with_seed_js.mockImplementation(() => {
        if (!opens) throw new Error("The seed does not open this ballot")
        return {
            ballot_hash: HASH,
            auditable_ballot: {config: STYLE},
            decoded_contests: firstCandidateChosen(STYLE),
        }
    })
}

/** The public record of the scenario: the event's config with its policy,
 * the bucket, the log's receipt and checkpoint, and the locator's ballot. */
const serveRecord = (s: IAuditedScenario, withPart = true) => {
    net.serve(
        publicConfigUrl(SETTINGS.PUBLIC_BUCKET_URL, IDS),
        JSON.stringify({
            tenant_id: TENANT_ID,
            election_event_id: EVENT_ID,
            election_event_presentation: {vitrine: {policy: s.policy}},
        })
    )
    net.serve(bucketUrlOf(), bucketAnswer(s.ballots))
    net.serve(receiptUrlOf(s.entry, s.index), s.receipt)
    net.serve(receiptUrlOf(s.received, s.receivedIndex), s.receivedReceipt)
    net.serve(
        `${LOG_URLS.ballots}checkpoint`,
        s.ballots.checkpoint(s.ballots.entries.length, WITNESSES)
    )
    // The events log, read for successor policies: it has none.
    net.serve(`${LOG_URLS.events}checkpoint`, EVENTS.checkpoint(0, WITNESSES))
    if (withPart) {
        recordOpening()
        net.serve(SETTINGS.HASURA_URL, located(s), 200, "POST")
    }
}

/** The audit code's fragment, as the voting portal's QR code holds it. */
const fragment = (s: IAuditedScenario, ballotId = BALLOT_ID) =>
    `#${auditFragment({
        tenantId: TENANT_ID,
        eventId: EVENT_ID,
        electionId: ELECTION_ID,
        ballotId: hexToBytes(ballotId),
        seed: hexToBytes(SEED),
        policyHash: hexToBytes(s.policyId.replace(/^sha256:/, "")),
    })}`

const renderScreen = (
    hash: string,
    settings: Partial<GlobalSettings> = {},
    page: string = PAGE
) => {
    const deps: Partial<IAuditedDeps> = {
        loadSdk: async () => currentSdk,
        fetch: net.fetch,
        now: () => NOW,
        location: () => `https://hub.test${PAGE}${hash}`,
    }
    return render(
        <ThemeProvider theme={theme}>
            <SettingsContext.Provider
                value={{loaded: true, globalSettings: {...SETTINGS, ...settings}}}
            >
                <MemoryRouter initialEntries={[{pathname: page, hash}]}>
                    <Routes>
                        <Route path={AUDIT_ROUTE} element={<AuditScanScreen deps={deps} />} />
                        <Route path={AUDITED_ROUTE} element={<AuditedScreen deps={deps} />} />
                    </Routes>
                </MemoryRouter>
            </SettingsContext.Provider>
        </ThemeProvider>
    )
}

const stateOf = async () => screen.findByTestId("audited-state")

const checkStates = () =>
    Object.fromEntries(
        ["record", "secret", "decoded"].map((key) => [
            key,
            document.querySelector(`.audited-check-${key}`)?.getAttribute("data-state"),
        ])
    )

const locatorCalls = () => net.calls.filter((c) => c.url === SETTINGS.HASURA_URL)

describe("the audit screen", () => {
    it("opens the ballot the audit code names, in the browser, for the voter to compare", async () => {
        const s = auditedScenario()
        serveRecord(s)
        renderScreen(fragment(s))

        const compare = await screen.findByText("auditedScreen.compare.question")
        expect(compare).toBeInTheDocument()
        expect(compare.closest(".audit-scan-result")).not.toBeNull()
        // The seed went to sequent-core, here, and nowhere else.
        expect(sequentCore.open_hashable_ballot_with_seed_js).toHaveBeenCalledWith(
            publicPart().hashable_ballot,
            JSON.stringify(STYLE),
            SEED
        )
        expect(net.calls.some((c) => String(c.init?.body ?? "").includes(SEED))).toBe(false)
        expect(net.calls.some((c) => c.url.includes(SEED))).toBe(false)
        expect(checkStates()).toEqual({record: "done", secret: "done", decoded: "done"})
        // The hub's own header and words, the Audited tag and the full ID.
        expect(document.querySelector(".hub-header-name")).toHaveTextContent("h1")
        expect(document.querySelector(".hub-header-strip")).toHaveTextContent(
            'auditedScreen.header.strip.withOperator {"operator":"hubco1"}'
        )
        expect(screen.getByText("auditedScreen.tag")).toBeInTheDocument()
        expect(document.querySelector(".full-tracking-id-value")).toHaveTextContent(TRACKING_ID)
        expect(screen.getByText(/^auditedScreen\.note\.named/)).toHaveTextContent('"hub":"h1"')
        expect(screen.getByText("auditedScreen.compare.steps.decoded.title")).toBeInTheDocument()
        expect(screen.getByText(/^auditedScreen\.checks\.record\.text/)).toHaveTextContent(
            `"index":${s.index}`
        )
        // The decoded choice: the first candidate.
        const choices = document.querySelector(".audited-selections-list") as HTMLElement
        expect(within(choices).getByText("Alice Example")).toBeInTheDocument()
        expect(screen.queryByRole("button", {name: /print/i})).toBeNull()

        // Nothing went with credentials, and the hub's server heard only of
        // the whole Tracking ID, which the locator needs, never the code.
        expect(net.calls.every((c) => c.init?.credentials === "omit")).toBe(true)
        expect(net.requests()).toEqual(
            expect.arrayContaining([
                `GET ${bucketUrlOf()}`,
                `GET ${receiptUrlOf(s.entry, s.index)}`,
                `POST ${SETTINGS.HASURA_URL}`,
            ])
        )

        fireEvent.click(document.querySelector(".audit-compare-yes") as HTMLElement)
        const back = document.querySelector(".audit-compare-back") as HTMLAnchorElement
        expect(back).toHaveTextContent("auditedScreen.compare.match.back")
        expect(back.getAttribute("href")).toBe(
            `https://vote.test/tenant/${TENANT_ID}/event/${EVENT_ID}/election/${ELECTION_ID}/start`
        )
    })

    it("goes back in the browser's history without a voting site", async () => {
        const s = auditedScenario()
        serveRecord(s)
        renderScreen(fragment(s), {VOTING_PORTAL_URL: undefined, HUB_NAME: undefined})
        await screen.findByText("auditedScreen.compare.question")
        expect(document.querySelector(".hub-header-name")).toHaveTextContent(
            "auditedScreen.header.unnamed"
        )
        expect(screen.getByText(/^auditedScreen\.note\.unnamed/)).toBeInTheDocument()
        fireEvent.click(document.querySelector(".audit-compare-yes") as HTMLElement)
        const back = jest.spyOn(window.history, "back").mockImplementation(() => undefined)
        fireEvent.click(document.querySelector(".audit-compare-back") as HTMLElement)
        expect(back).toHaveBeenCalled()
    })

    it("never opens, or fetches, a cast ballot", async () => {
        const s = auditedScenario({}, "cast")
        serveRecord(s)
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-cast")
        expect(locatorCalls()).toEqual([])
        expect(screen.queryByText("auditedScreen.tag")).toBeNull()
    })

    it("says so when the code isn't an audit code, and asks nothing", async () => {
        renderScreen("#v1.AAAA")
        expect(await stateOf()).toHaveClass("audited-state-bad-link")
        expect(net.calls).toEqual([])
    })

    it("says a newer code needs a newer verifier, and asks nothing", async () => {
        const s = auditedScenario()
        renderScreen(fragment(s).replace("#v1.", "#v2."))
        expect(await stateOf()).toHaveClass("audited-state-newer-code")
        expect(net.calls).toEqual([])
    })

    it("asks to scan the code on the voting screen at the old address", async () => {
        const s = auditedScenario()
        renderScreen(`#id=${TRACKING_ID}&policy=${s.policyId}`, {}, OLD_PAGE)
        expect(await stateOf()).toHaveClass("audited-state-scan-code")
        expect(net.calls).toEqual([])
    })

    it("says so when the election's policy can't be had", async () => {
        const s = auditedScenario()
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-no-policy")
        expect(state.querySelector(".audited-state-retry")).not.toBeNull()
    })

    it("says so when the record has no such ballot, and tries again when asked", async () => {
        const s = auditedScenario()
        serveRecord(s)
        net.forget(bucketUrlOf())
        net.serve(bucketUrlOf(), JSON.stringify({entries: []}))
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-not-found")
        expect(locatorCalls()).toEqual([])

        net.serve(bucketUrlOf(), bucketAnswer(s.ballots))
        fireEvent.click(state.querySelector(".audited-state-retry") as HTMLElement)
        expect(await screen.findByText("auditedScreen.compare.question")).toBeInTheDocument()
    })

    it("shows nothing of a ballot the log doesn't prove audited", async () => {
        const s = auditedScenario()
        serveRecord(s)
        // The log answers with its receipt for another entry.
        net.serve(receiptUrlOf(s.entry, s.index), s.ballots.receipt(0, 3, WITNESSES))
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-record-failed")
        expect(state).toHaveAttribute("role", "alert")
        expect(checkStates()).toEqual({record: "failed", secret: "waiting", decoded: "waiting"})
        expect(screen.queryByText("auditedScreen.compare.question")).toBeNull()
    })

    it("fails the audit of a ballot that isn't the one the code names", async () => {
        const s = auditedScenario()
        serveRecord(s)
        trackingOk = false
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-mismatch")
        expect(checkStates()).toEqual({record: "done", secret: "failed", decoded: "waiting"})
        expect(sequentCore.open_hashable_ballot_with_seed_js).not.toHaveBeenCalled()
        expect(screen.queryByText("Alice Example")).toBeNull()
        expect(screen.queryByText("auditedScreen.tag")).toBeNull()
    })

    it("fails the audit when the code's seed doesn't open the ballot", async () => {
        const s = auditedScenario()
        serveRecord(s)
        recordOpening(false)
        renderScreen(fragment(s))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-mismatch")
        expect(checkStates()).toEqual({record: "done", secret: "done", decoded: "failed"})
        expect(screen.queryByText("Alice Example")).toBeNull()
        expect(screen.queryByText("auditedScreen.tag")).toBeNull()
    })

    it("says so when the locator doesn't have the audited ballot yet", async () => {
        const s = auditedScenario()
        serveRecord(s, false)
        net.serve(
            SETTINGS.HASURA_URL,
            JSON.stringify({data: {locate_ballot: {status: "not-found"}}}),
            200,
            "POST"
        )
        renderScreen(fragment(s))
        expect(await stateOf()).toHaveClass("audited-state-no-content")
        await waitFor(() => expect(checkStates().record).toBe("done"))
    })
})

describe("the audit screen, with the real SDK", () => {
    // The real SDK checks the answer; sequent-core's hash and opening are the
    // mock's (its WASM doesn't load in Jest).
    beforeEach(() => {
        currentSdk = realSdk
    })

    const located = (s: IV3AuditedScenario, tracking = s.answer) =>
        JSON.stringify({
            data: {
                locate_ballot: {
                    status: "found",
                    ballot_id: s.trackingId,
                    content: null,
                    public_part: {...publicPart(), tracking},
                },
            },
        })

    const consistencyUrl = (s: IV3AuditedScenario) =>
        `${LOG_URLS.ballots}proof/consistency/${s.head0Size}/${s.ballots.entries.length}`

    const serveV2 = (
        s: IV3AuditedScenario,
        o: {tracking?: IV3AuditedScenario["answer"]; withoutReceived?: boolean} = {}
    ) => {
        net.serve(
            publicConfigUrl(SETTINGS.PUBLIC_BUCKET_URL, IDS),
            JSON.stringify({
                tenant_id: TENANT_ID,
                election_event_id: EVENT_ID,
                election_event_presentation: {vitrine: {policy: s.policy}},
            })
        )
        const listed = JSON.parse(bucketAnswer(s.ballots)) as {
            entries: {index: number; entry: string}[]
        }
        if (o.withoutReceived) {
            listed.entries = listed.entries.filter((e) => e.index !== s.receivedIndex)
        }
        net.serve(bucketUrlOf(LOG_SERVER, "e/ballots", s.trackingId), JSON.stringify(listed))
        net.serve(receiptUrlOf(s.entry, s.index), s.receipt)
        net.serve(receiptUrlOf(s.received, s.receivedIndex), s.receivedReceipt)
        net.serve(consistencyUrl(s), s.ballots.consistency(s.head0Size, s.ballots.entries.length))
        net.serve(
            `${LOG_URLS.ballots}checkpoint`,
            s.ballots.checkpoint(s.ballots.entries.length, WITNESSES)
        )
        net.serve(`${LOG_URLS.events}checkpoint`, EVENTS.checkpoint(0, WITNESSES))
        recordOpening()
        net.serve(SETTINGS.HASURA_URL, located(s, o.tracking), 200, "POST")
    }

    it("proves the received entry the answer makes, and that the log extends head0", async () => {
        const s = v3AuditedScenario({digestHex: HASH})
        serveV2(s)
        renderScreen(fragment(s, s.ballotId))
        expect(await screen.findByText("auditedScreen.compare.question")).toBeInTheDocument()
        const asked = net.requests()
        expect(asked).toContain(`GET ${receiptUrlOf(s.received, s.receivedIndex)}`)
        expect(asked).toContain(`GET ${consistencyUrl(s)}`)
        expect(checkStates()).toEqual({record: "done", secret: "done", decoded: "done"})
        expect(screen.getByText("auditedScreen.tag")).toBeInTheDocument()
    })

    it.each([
        ["head0's time", {head_time: String(NOW - 99)}],
        ["head0's note", {head_note: "logs.acme.example/e/ballots\n2\nAAAA\n\n"}],
    ])("fails when the answer's %s isn't what the log recorded", async (_what, change) => {
        const s = v3AuditedScenario({digestHex: HASH})
        serveV2(s, {tracking: {...s.answer, ...change}})
        renderScreen(fragment(s, s.ballotId))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-mismatch")
        expect(checkStates()).toEqual({record: "done", secret: "failed", decoded: "waiting"})
        expect(sequentCore.open_hashable_ballot_with_seed_js).not.toHaveBeenCalled()
        expect(screen.queryByText("auditedScreen.tag")).toBeNull()
    })

    it("fails the record when head0 is not a checkpoint the log extends", async () => {
        const s = v3AuditedScenario({digestHex: HASH, foreignHead0: true})
        serveV2(s)
        renderScreen(fragment(s, s.ballotId))
        const state = await stateOf()
        expect(state).toHaveClass("audited-state-record-failed")
        expect(net.requests()).toContain(`GET ${consistencyUrl(s)}`)
        expect(sequentCore.open_hashable_ballot_with_seed_js).not.toHaveBeenCalled()
    })

    it("fails the record when the log has no received entry before the audit", async () => {
        const s = v3AuditedScenario({digestHex: HASH})
        serveV2(s, {withoutReceived: true})
        renderScreen(fragment(s, s.ballotId))
        expect(await stateOf()).toHaveClass("audited-state-record-failed")
        expect(locatorCalls()).toHaveLength(0)
    })

    it("says so, and shows nothing, when the log doesn't answer for head0", async () => {
        const s = v3AuditedScenario({digestHex: HASH})
        serveV2(s)
        net.forget(consistencyUrl(s))
        net.serve(consistencyUrl(s), "", 503)
        renderScreen(fragment(s, s.ballotId))
        expect(await stateOf()).toHaveClass("audited-state-unavailable")
        expect(screen.queryByText("auditedScreen.compare.question")).toBeNull()
    })
})
