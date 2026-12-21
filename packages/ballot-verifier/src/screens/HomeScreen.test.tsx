// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useState} from "react"
import {act, render, screen, waitFor, within} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {MockedProvider, MockedResponse} from "@apollo/client/testing"
import {configureStore} from "@reduxjs/toolkit"
import {Provider} from "react-redux"
import {MemoryRouter, Route, Routes} from "react-router-dom"
import {ThemeProvider} from "@mui/material"
import {theme} from "@sequentech/ui-essentials"
import "../services/i18n"
import {HomeScreen} from "./HomeScreen"
import {ConfirmationScreen} from "./ConfirmationScreen"
import {IConfirmationBallot, provideBallotService} from "../services/BallotService"
import {EVoterSignatureCheck} from "../services/voterSignature"
import {TenantEventProvider} from "../providers/TenantEventContext"
import ballotStyles from "../store/ballotStyles/ballotStylesSlice"
import {GET_BALLOT_STYLES} from "../queries/GetBallotStyles"
import {resetSequentCore, sequentCore} from "../__mocks__/sequentCore"
import {
    ballotStyle,
    credentialBallot,
    flipLastBit,
    IDS,
    multiContestBallot,
    recordSequentCore,
    RecordedBallot,
    sampleBallot,
    singleContestBallot,
    VOTER_CREDENTIAL_ISSUER,
    withModifiedSignature,
} from "../__mocks__/auditableBallots"

const eventPath = `/tenant/${IDS.tenant}/event/${IDS.event}`
const PUBLICATION_ID = "publication-1"

/** What the ballot styles query answers when the given ballots' styles are published. */
const publishedStyles = (
    published: RecordedBallot[],
    eventId: string = IDS.event
): MockedResponse => ({
    request: {query: GET_BALLOT_STYLES},
    result: {
        data: {
            sequent_backend_ballot_publication: [
                {id: PUBLICATION_ID, published_at: "2026-01-10T00:00:00Z"},
            ],
            sequent_backend_ballot_style: published.map(({ballot}) => ({
                id: ballot.config.id,
                ballot_publication_id: PUBLICATION_ID,
                election_id: ballot.config.election_id,
                election_event_id: eventId,
                status: null,
                tenant_id: IDS.tenant,
                ballot_eml: JSON.stringify(ballot.config),
                ballot_signature: null,
                created_at: "2026-01-10T00:00:00Z",
                area_id: null,
                annotations: null,
                labels: null,
                last_updated_at: "2026-01-10T00:00:00Z",
                deleted_at: null,
            })),
        },
    },
})

/** Holds the import state the way App does, and reports every verified ballot. */
function renderImportStep(
    published: RecordedBallot | null = null,
    ballotStylesResponse: MockedResponse = publishedStyles(published ? [published] : [])
) {
    const reported = jest.fn<void, [IConfirmationBallot | null]>()
    const VerifierSteps = () => {
        const [confirmationBallot, setConfirmationBallot] = useState<IConfirmationBallot | null>(
            null
        )
        const [ballotId, setBallotId] = useState("")
        const [fileName, setFileName] = useState("")
        return (
            <Routes>
                <Route
                    path={`${eventPath}/start`}
                    element={
                        <HomeScreen
                            confirmationBallot={confirmationBallot}
                            setConfirmationBallot={(ballot) => {
                                reported(ballot)
                                setConfirmationBallot(ballot)
                            }}
                            ballotId={ballotId}
                            setBallotId={setBallotId}
                            fileName={fileName}
                            setFileName={setFileName}
                            ballotService={provideBallotService()}
                        />
                    }
                />
                <Route
                    path={`${eventPath}/confirmation`}
                    element={
                        <ConfirmationScreen
                            confirmationBallot={confirmationBallot}
                            ballotId={ballotId}
                        />
                    }
                />
            </Routes>
        )
    }
    render(
        <ThemeProvider theme={theme}>
            <Provider store={configureStore({reducer: {ballotStyles}})}>
                <MockedProvider mocks={[ballotStylesResponse]} addTypename={false}>
                    <MemoryRouter initialEntries={[`${eventPath}/start`]}>
                        <TenantEventProvider tenantId={IDS.tenant} eventId={IDS.event}>
                            <VerifierSteps />
                        </TenantEventProvider>
                    </MemoryRouter>
                </MockedProvider>
            </Provider>
        </ThemeProvider>
    )
    return {reported, lastReported: () => reported.mock.lastCall?.[0]}
}

const ballotIdField = () => screen.getByRole("textbox", {name: "Ballot ID"})
const nextButton = () => screen.getByRole("button", {name: "Next"})
const importError = () => screen.queryByRole("alert")

async function importFile(contents: string, name = "audited-ballot.json") {
    // Lets the mocked ballot styles query answer before the file is dropped.
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)))
    const dropZone = screen.getByTestId("drop-label-file")
    userEvent.upload(
        screen.getByTestId("drop-input-file"),
        new File([contents], name, {type: "application/json"})
    )
    // The drop zone stays busy until the verifier has finished with the file.
    await waitFor(() => expect(dropZone).toHaveAttribute("aria-busy", "false"))
}

const expectAccepted = async (fileName: string) => {
    expect(await screen.findByText("Uploaded", {exact: true})).toBeVisible()
    expect(screen.getAllByText(fileName)).not.toHaveLength(0)
    expect(importError()).not.toBeInTheDocument()
}

const expectRejected = async () => {
    const alert = await screen.findByRole("alert")
    expect(alert).toHaveTextContent("Error")
    expect(alert).toHaveTextContent(
        "There was a problem importing the auditable ballot. Did you choose the right file?"
    )
    expect(screen.queryByText("Uploaded", {exact: true})).not.toBeInTheDocument()
}

const expectCiphertextRejected = async () => {
    const alert = await screen.findByRole("alert")
    expect(alert).toHaveTextContent("Ballot verification failed")
    expect(alert).toHaveTextContent(
        "is not the encryption of the plaintext and randomness it contains"
    )
    expect(screen.queryByText("Uploaded", {exact: true})).not.toBeInTheDocument()
}

const voterSignatureOf = ({ballot}: RecordedBallot) => {
    if (ballot.voter_credential) return EVoterSignatureCheck.CREDENTIALED
    return ballot.voter_ballot_signature
        ? EVoterSignatureCheck.SIGNED
        : EVoterSignatureCheck.UNSIGNED
}

const confirmationOf = (
    recorded: RecordedBallot,
    voterSignature: EVoterSignatureCheck = voterSignatureOf(recorded)
) => ({
    ballot_hash: recorded.ballotId,
    ballot_id: recorded.ballotId,
    election_config: recorded.ballot.config,
    decoded_questions: recorded.decoded,
    voter_signature: voterSignature,
})

const voterSignatureError = () => screen.getByTestId("voter-signature-error")
const voterSignatureResult = () => screen.findByTestId("voter-signature-result")
const SIGNATURE_LINE = "Voter signature: valid"
const CREDENTIAL_LINE = "Voter credential: valid, issued by the event's published credential issuer"

const expectVoterSignatureRefused = async () => {
    await waitFor(() => expect(voterSignatureError()).toBeVisible())
    expect(voterSignatureError()).toHaveTextContent("Ballot verification failed")
    expect(voterSignatureError()).toHaveTextContent(
        "This election event requires every ballot to carry its voter's signature and voter credential"
    )
    expect(screen.getByText(/problem importing/)).not.toBeVisible()
    expect(screen.queryByText("Uploaded", {exact: true})).not.toBeInTheDocument()
}

/** The ballot without the given fields, as a file stripped of them would be. */
const without = (ballot: RecordedBallot["ballot"], fields: readonly string[]) =>
    Object.fromEntries(Object.entries(ballot).filter(([field]) => !fields.includes(field)))

beforeEach(() => {
    resetSequentCore()
    jest.spyOn(console, "log").mockImplementation(() => undefined)
    jest.spyOn(console, "info").mockImplementation(() => undefined)
})
afterEach(() => jest.restoreAllMocks())

describe("comparing the audited ballot style with the published one", () => {
    it("checks the original signed ballot while displaying the published presentation", async () => {
        const single = singleContestBallot()
        const published = {
            ...single,
            ballot: {
                ...single.ballot,
                config: {...single.ballot.config, description: "Published presentation"},
            },
        }
        recordSequentCore(single)
        const {lastReported} = renderImportStep(published)

        await importFile(JSON.stringify(single.ballot))

        await expectAccepted("audited-ballot.json")
        expect(sequentCore.hash_auditable_ballot_js).toHaveBeenCalledWith(single.ballot)
        expect(sequentCore.verify_ballot_signature_js).toHaveBeenCalledWith(
            single.ballotId,
            single.ballot.config.election_id,
            single.ballot
        )
        expect(lastReported()).toEqual({
            ...confirmationOf(single),
            election_config: published.ballot.config,
        })
    })

    it("rejects a ballot whose ballot style carries another public key", async () => {
        const single = singleContestBallot()
        const forged = {
            ...single.ballot,
            config: {...single.ballot.config, public_key: {public_key: "forged", is_demo: false}},
        }
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)

        await importFile(JSON.stringify(forged))

        await waitFor(() => expect(screen.getByTestId("style-error")).toBeVisible())
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })

    it("accepts a ballot of the legacy version with a warning", async () => {
        const single = singleContestBallot()
        const legacy = {...single.ballot, version: 2}
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)

        await importFile(JSON.stringify(legacy))

        await waitFor(() => expect(screen.getByTestId("legacy-ballot-warning")).toBeVisible())
        expect(lastReported()).toEqual(confirmationOf(single))
    })
})

describe("importing an audited ballot", () => {
    it("verifies a signed single-contest ballot and continues once its ballot ID is entered", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)
        expect(nextButton()).toBeDisabled()

        await importFile(JSON.stringify(single.ballot))

        await expectAccepted("audited-ballot.json")
        expect(lastReported()).toEqual(confirmationOf(single))
        // A verified file alone is not enough: the voter must supply the ballot ID.
        expect(nextButton()).toBeDisabled()
        userEvent.type(ballotIdField(), single.ballotId)
        expect(nextButton()).toBeEnabled()
        userEvent.click(nextButton())
        expect(
            await screen.findByRole("heading", {name: "Verify your ballot selections"})
        ).toBeVisible()
    })

    it("falls back to the multi-contest format and hashes the ballot in that format", async () => {
        const multi = multiContestBallot()
        recordSequentCore(multi)
        const {lastReported} = renderImportStep(multi)

        await importFile(JSON.stringify(multi.ballot))

        await expectAccepted("audited-ballot.json")
        expect(lastReported()).toEqual(confirmationOf(multi))
        userEvent.type(ballotIdField(), multi.ballotId)
        expect(nextButton()).toBeEnabled()
    })

    // sequent-core accepts a ballot with neither signature field as unsigned
    // (ballot.rs), and so does the verifier unless the event requires them.
    it.each([
        ["absent", undefined],
        ["null", null],
    ])(
        "accepts a ballot whose voter signature fields are %s when the published ballot style names no credential issuer",
        async (_form, missing) => {
            const single = singleContestBallot()
            const unsigned = {
                ...single.ballot,
                voter_signing_pk: missing,
                voter_ballot_signature: missing,
            }
            recordSequentCore(single)
            const {lastReported} = renderImportStep(single)

            await importFile(JSON.stringify(unsigned))

            await expectAccepted("audited-ballot.json")
            expect(lastReported()).toEqual(confirmationOf(single, EVoterSignatureCheck.UNSIGNED))
            userEvent.type(ballotIdField(), single.ballotId)
            userEvent.click(nextButton())
            expect(
                await screen.findByRole("heading", {name: "Verify your ballot selections"})
            ).toBeVisible()
            expect(screen.queryByTestId("voter-signature-result")).not.toBeInTheDocument()
        }
    )

    it("shows only the voter signature result for a ballot signed without a credential", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        renderImportStep(single)
        await importFile(JSON.stringify(single.ballot))
        await expectAccepted("audited-ballot.json")

        userEvent.type(ballotIdField(), single.ballotId)
        userEvent.click(nextButton())

        const result = await voterSignatureResult()
        expect(within(result).getByText(SIGNATURE_LINE)).toBeVisible()
        expect(within(result).queryByText(CREDENTIAL_LINE)).not.toBeInTheDocument()
    })

    it.each([
        ["single-contest", singleContestBallot],
        ["multi-contest", multiContestBallot],
    ])(
        "rejects a %s ballot whose signature was modified, then accepts the original again",
        async (_format, recorded) => {
            const valid = recorded()
            recordSequentCore(valid)
            const {lastReported} = renderImportStep(valid)
            await importFile(JSON.stringify(valid.ballot))
            await expectAccepted("audited-ballot.json")
            userEvent.type(ballotIdField(), valid.ballotId)

            await importFile(JSON.stringify(withModifiedSignature(valid.ballot)), "broken.json")

            await expectRejected()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()

            await importFile(JSON.stringify(valid.ballot))
            await expectAccepted("audited-ballot.json")
            expect(nextButton()).toBeEnabled()
        }
    )

    it.each([
        ["malformed JSON", "{invalid JSON"],
        ["a JSON document that is not an auditable ballot", JSON.stringify({ballot: "none"})],
        [
            "a ballot without its ballot style",
            JSON.stringify({...singleContestBallot().ballot, config: null}),
        ],
    ])("rejects %s after a verified import", async (_case, contents) => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)
        await importFile(JSON.stringify(single.ballot))
        await expectAccepted("audited-ballot.json")
        userEvent.type(ballotIdField(), single.ballotId)

        await importFile(contents, "broken.json")

        await expectRejected()
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })

    it("rejects a ballot that sequent-core decodes to nothing", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        sequentCore.decode_auditable_ballot_js.mockReturnValue(undefined)
        const {lastReported} = renderImportStep(single)

        await importFile(JSON.stringify(single.ballot))

        await expectRejected()
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })

    it.each([
        ["single-contest", singleContestBallot, "verify_ballot_signature_js", false],
        ["single-contest", singleContestBallot, "verify_ballot_signature_js", null],
        ["combined-contest", multiContestBallot, "verify_multi_ballot_signature_js", false],
        ["combined-contest", multiContestBallot, "verify_multi_ballot_signature_js", null],
    ] as const)(
        "rejects a signed %s ballot when verification does not succeed",
        async (_format, recorded, binding, answer) => {
            const valid = recorded()
            recordSequentCore(valid)
            const {lastReported} = renderImportStep(valid)
            await importFile(JSON.stringify(valid.ballot))
            await expectAccepted("audited-ballot.json")
            sequentCore[binding].mockReturnValue(answer)
            await importFile(JSON.stringify(valid.ballot), "unverified.json")
            await expectRejected()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()
        }
    )

    it("selects the combined ballot decoder without trying the single-contest decoder", async () => {
        const valid = multiContestBallot()
        recordSequentCore(valid)
        renderImportStep(valid)
        await importFile(JSON.stringify(valid.ballot))
        await expectAccepted("audited-ballot.json")
        expect(sequentCore.decode_auditable_multi_ballot_js).toHaveBeenCalledWith(valid.ballot)
        expect(sequentCore.decode_auditable_ballot_js).not.toHaveBeenCalled()
    })

    it("ignores an empty file", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {reported} = renderImportStep(single)

        await importFile("", "empty.json")

        expect(importError()).not.toBeInTheDocument()
        expect(screen.queryByText("Uploaded", {exact: true})).not.toBeInTheDocument()
        expect(reported).not.toHaveBeenCalled()
        expect(nextButton()).toBeDisabled()
    })

    // sequent-core rejects a signature without its public key, and the reverse
    // (INCOMPLETE_BALLOT_SIGNATURE_ERROR), in either ballot format.
    it.each([
        ["single-contest", "voter_signing_pk", singleContestBallot],
        ["single-contest", "voter_ballot_signature", singleContestBallot],
        ["multi-contest", "voter_signing_pk", multiContestBallot],
        ["multi-contest", "voter_ballot_signature", multiContestBallot],
    ] as const)(
        "rejects a signed %s ballot whose %s was removed",
        async (_format, field, recorded) => {
            const valid = recorded()
            const {[field]: _removed, ...incomplete} = valid.ballot
            recordSequentCore(valid)
            const {lastReported} = renderImportStep(valid)

            await importFile(JSON.stringify(incomplete), "incomplete.json")

            await expectRejected()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()
        }
    )
})

describe("checking the credential of a signed ballot", () => {
    it("accepts a ballot whose credential the published issuer gave for its event and key", async () => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        const {lastReported} = renderImportStep(valid)

        await importFile(JSON.stringify(valid.ballot))

        await expectAccepted("audited-ballot.json")
        expect(sequentCore.verify_voter_credential_js).toHaveBeenCalledWith(
            valid.ballot.voter_credential,
            VOTER_CREDENTIAL_ISSUER,
            IDS.tenant,
            IDS.event,
            valid.ballot.voter_signing_pk
        )
        expect(lastReported()).toEqual(confirmationOf(valid))
    })

    it("checks the credential against the published issuer, not one the file names", async () => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        renderImportStep(valid)
        const otherIssuer = {...VOTER_CREDENTIAL_ISSUER, public_key: "another-issuer-public-key"}

        await importFile(
            JSON.stringify({
                ...valid.ballot,
                config: {...valid.ballot.config, voter_credential_issuer: otherIssuer},
            })
        )

        await expectAccepted("audited-ballot.json")
        expect(sequentCore.verify_voter_credential_js).not.toHaveBeenCalledWith(
            expect.anything(),
            otherIssuer,
            expect.anything(),
            expect.anything(),
            expect.anything()
        )
    })

    it.each([
        [
            "has another issuer signature",
            {signature: flipLastBit(credentialBallot().ballot.voter_credential!.signature)},
        ],
        [
            "is for another event",
            {
                statement: {
                    ...credentialBallot().ballot.voter_credential!.statement,
                    election_event_id: "another-event",
                },
            },
        ],
        [
            "is for another key",
            {
                statement: {
                    ...credentialBallot().ballot.voter_credential!.statement,
                    voter_signing_pk: "another-key",
                },
            },
        ],
    ])("rejects a ballot whose credential %s", async (_case, change) => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        const {lastReported} = renderImportStep(valid)

        await importFile(
            JSON.stringify({
                ...valid.ballot,
                voter_credential: {...valid.ballot.voter_credential!, ...change},
            }),
            "tampered.json"
        )

        await expectRejected()
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })

    it("rejects a credential when the published ballot style names no issuer", async () => {
        const valid = credentialBallot()
        const {voter_credential_issuer: _issuer, ...config} = valid.ballot.config
        const withoutIssuer = {...valid, ballot: {...valid.ballot, config}}
        recordSequentCore(withoutIssuer)
        const {lastReported} = renderImportStep(withoutIssuer)

        await importFile(JSON.stringify(withoutIssuer.ballot))

        await expectRejected()
        expect(sequentCore.verify_voter_credential_js).not.toHaveBeenCalled()
        expect(lastReported()).toBeNull()
    })

    it("rejects a credential on a ballot that no key signed", async () => {
        const valid = credentialBallot()
        const {voter_credential_issuer: _issuer, ...config} = valid.ballot.config
        const withoutIssuer = {...valid, ballot: {...valid.ballot, config}}
        recordSequentCore(withoutIssuer)
        const {lastReported} = renderImportStep(withoutIssuer)

        await importFile(
            JSON.stringify(
                without(withoutIssuer.ballot, ["voter_signing_pk", "voter_ballot_signature"])
            ),
            "unsigned.json"
        )

        await expectRejected()
        expect(sequentCore.verify_voter_credential_js).not.toHaveBeenCalled()
        expect(lastReported()).toBeNull()
    })

    it("shows the voter signature and credential results once the ballot is verified", async () => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        renderImportStep(valid)
        await importFile(JSON.stringify(valid.ballot))
        await expectAccepted("audited-ballot.json")

        userEvent.type(ballotIdField(), valid.ballotId)
        userEvent.click(nextButton())

        const result = await voterSignatureResult()
        expect(within(result).getByText(SIGNATURE_LINE)).toBeVisible()
        expect(within(result).getByText(CREDENTIAL_LINE)).toBeVisible()
    })

    it("rejects a credentialed ballot whose voter signature has a flipped bit", async () => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        const {lastReported} = renderImportStep(valid)

        await importFile(JSON.stringify(withModifiedSignature(valid.ballot)), "tampered.json")

        await expectRejected()
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })
})

describe("requiring the voter signature and credential that the event's ballot style names", () => {
    it.each([
        ["its voter signature", ["voter_signing_pk", "voter_ballot_signature"]],
        ["the public key of its voter signature", ["voter_signing_pk"]],
        ["its voter credential", ["voter_credential"]],
        [
            "its voter signature and credential",
            ["voter_signing_pk", "voter_ballot_signature", "voter_credential"],
        ],
    ] as const)(
        "refuses a ballot without %s when the published ballot style names a credential issuer",
        async (_case, fields) => {
            const valid = credentialBallot()
            recordSequentCore(valid)
            const {lastReported} = renderImportStep(valid)

            await importFile(JSON.stringify(without(valid.ballot, fields)), "stripped.json")

            await expectVoterSignatureRefused()
            expect(sequentCore.verify_voter_credential_js).not.toHaveBeenCalled()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()
        }
    )

    it("clears the refusal when the complete ballot is imported next", async () => {
        const valid = credentialBallot()
        recordSequentCore(valid)
        const {lastReported} = renderImportStep(valid)
        await importFile(
            JSON.stringify(without(valid.ballot, ["voter_credential"])),
            "stripped.json"
        )
        await expectVoterSignatureRefused()

        await importFile(JSON.stringify(valid.ballot))

        await expectAccepted("audited-ballot.json")
        expect(voterSignatureError()).not.toBeVisible()
        expect(lastReported()).toEqual(confirmationOf(valid))
    })

    // The Voting Portal signs only ballots that reach the ballot box.
    it("accepts an unsigned demo ballot, which the Voting Portal does not sign", async () => {
        const valid = credentialBallot()
        const config = {
            ...valid.ballot.config,
            public_key: {...valid.ballot.config.public_key!, is_demo: true},
        }
        const demo = {...valid, ballot: {...valid.ballot, config}}
        recordSequentCore(demo)
        const {lastReported} = renderImportStep(demo)

        await importFile(
            JSON.stringify(
                without(demo.ballot, [
                    "voter_signing_pk",
                    "voter_ballot_signature",
                    "voter_credential",
                ])
            )
        )

        await expectAccepted("audited-ballot.json")
        expect(lastReported()).toEqual(confirmationOf(demo, EVoterSignatureCheck.UNSIGNED))
    })
})

describe("reproducing the ciphertext of an audited ballot", () => {
    const formats = [
        ["single-contest", singleContestBallot, "verify_auditable_ballot_ciphertext_js"],
        ["multi-contest", multiContestBallot, "verify_auditable_multi_ballot_ciphertext_js"],
    ] as const

    it.each(formats)(
        "accepts a %s ballot whose plaintext and randomness reproduce its ciphertext",
        async (_format, recorded, binding) => {
            const valid = recorded()
            recordSequentCore(valid)
            const {lastReported} = renderImportStep(valid)

            await importFile(JSON.stringify(valid.ballot))

            await expectAccepted("audited-ballot.json")
            expect(sequentCore[binding]).toHaveBeenCalledWith(valid.ballot)
            expect(lastReported()).toEqual(confirmationOf(valid))
        }
    )

    it.each(formats)(
        "rejects a %s ballot whose ciphertext is not reproduced",
        async (_format, recorded, binding) => {
            const valid = recorded()
            recordSequentCore(valid)
            sequentCore[binding].mockReturnValue(false)
            const {lastReported} = renderImportStep(valid)

            await importFile(JSON.stringify(valid.ballot))

            await expectCiphertextRejected()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()
            expect(sequentCore.hash_auditable_ballot_js).not.toHaveBeenCalled()
            expect(sequentCore.hash_auditable_multi_ballot_js).not.toHaveBeenCalled()
        }
    )

    // sequent-core reports a ballot it cannot check at all (such as a malformed
    // public key) as an error, which says nothing about the ciphertext itself.
    it.each(formats)(
        "rejects a %s ballot that cannot be checked without calling it a mismatch",
        async (_format, recorded, binding) => {
            const valid = recorded()
            recordSequentCore(valid)
            sequentCore[binding].mockImplementation(() => {
                throw "Error checking the ballot: invalid public key"
            })
            const {lastReported} = renderImportStep(valid)

            await importFile(JSON.stringify(valid.ballot))

            await expectRejected()
            expect(lastReported()).toBeNull()
            expect(nextButton()).toBeDisabled()
            expect(sequentCore.hash_auditable_ballot_js).not.toHaveBeenCalled()
            expect(sequentCore.hash_auditable_multi_ballot_js).not.toHaveBeenCalled()
        }
    )
})

describe("the ballot style a ballot is shown with", () => {
    const unpublishedError = () => screen.getByTestId("unpublished-style-error")
    const unavailableError = () => screen.getByTestId("unavailable-style-error")

    it("uses the published ballot style instead of the copy in the file", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)
        const altered = {
            ...single.ballot,
            config: {
                ...single.ballot.config,
                description: "A description that only the file carries",
                election_event_presentation: {css: ".from-file {}"},
            },
        }

        await importFile(JSON.stringify(altered))

        await expectAccepted("audited-ballot.json")
        expect(lastReported()).toEqual(confirmationOf(single))
        expect(unpublishedError()).not.toBeVisible()
    })

    it("rejects a ballot whose ballot style is not published", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {lastReported} = renderImportStep(single)

        await importFile(
            JSON.stringify({
                ...single.ballot,
                config: {...single.ballot.config, id: "unpublished-ballot-style"},
            })
        )

        await waitFor(() => expect(unpublishedError()).toBeVisible())
        expect(screen.getByText(/problem importing/)).not.toBeVisible()
        expect(lastReported()).toBeNull()
        expect(nextButton()).toBeDisabled()
    })

    it("rejects a ballot whose ballot style is published for another election event", async () => {
        const single = singleContestBallot()
        recordSequentCore(single)
        const {lastReported} = renderImportStep(
            single,
            publishedStyles([single], "another-election-event")
        )

        await importFile(JSON.stringify(single.ballot))

        await waitFor(() => expect(unpublishedError()).toBeVisible())
        expect(lastReported()).toBeNull()
    })

    it.each([
        ["failed to load", {request: {query: GET_BALLOT_STYLES}, error: new Error("offline")}],
        ["have not loaded yet", {...publishedStyles([singleContestBallot()]), delay: 60_000}],
    ])(
        "does not report a ballot as unpublished when the ballot styles %s",
        async (_case, response: MockedResponse) => {
            const single = singleContestBallot()
            recordSequentCore(single)
            const {lastReported} = renderImportStep(single, response)

            await importFile(JSON.stringify(single.ballot))

            await waitFor(() => expect(unavailableError()).toBeVisible())
            expect(unpublishedError()).not.toBeVisible()
            expect(lastReported()).toBeNull()
        }
    )
})

describe("the sample ballot", () => {
    it("imports the generated sample and fills in its ballot ID", async () => {
        const sample = sampleBallot()
        recordSequentCore(sample)
        sequentCore.generate_sample_auditable_ballot_js.mockReturnValue(sample.ballot)
        const {lastReported} = renderImportStep()

        userEvent.click(screen.getByRole("button", {name: "Use a sample ballot"}))

        await expectAccepted("sample.json")
        expect(ballotIdField()).toHaveValue(sample.ballotId)
        expect(lastReported()).toEqual(confirmationOf(sample))
        expect(nextButton()).toBeEnabled()
        userEvent.clear(ballotIdField())
        expect(nextButton()).toBeDisabled()
    })

    it("leaves the form empty when no sample can be generated", async () => {
        sequentCore.generate_sample_auditable_ballot_js.mockImplementation(() => {
            throw "Error converting auditable ballot to json"
        })
        const {reported} = renderImportStep()

        userEvent.click(screen.getByRole("button", {name: "Use a sample ballot"}))

        expect(sequentCore.generate_sample_auditable_ballot_js).toHaveBeenCalled()
        expect(ballotIdField()).toHaveValue("")
        expect(screen.queryByText("Uploaded", {exact: true})).not.toBeInTheDocument()
        expect(reported).not.toHaveBeenCalled()
        expect(nextButton()).toBeDisabled()
    })
})

it("explains each step in a help dialog", async () => {
    renderImportStep()
    for (const [step, title] of [
        ["Step 1: Import your ballot", "Information: Import your ballot"],
        ["Step 2: Insert your ballot ID", "Information: Your ballot ID"],
    ]) {
        userEvent.click(
            within(screen.getByRole("heading", {name: new RegExp(step)})).getByRole("button")
        )
        const dialog = await screen.findByRole("dialog", {name: title})
        userEvent.click(within(dialog).getByRole("button", {name: "OK"}))
        await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    }
})
