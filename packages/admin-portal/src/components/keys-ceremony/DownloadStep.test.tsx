/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, cleanup, fireEvent, render, screen} from "@testing-library/react"
import {Sequent_Backend_Election_Event, Sequent_Backend_Keys_Ceremony} from "@/gql/graphql"
import {IKeysCeremonyTrusteeStatus as TStatus} from "@/services/KeyCeremony"
import {ETrusteeKeysErrorCode} from "@/services/serverCustodyErrors"
import {DownloadStep} from "./DownloadStep"

const mockGetCustodyRequest = jest.fn()

jest.mock("@apollo/client", () => ({
    gql: jest.fn(),
    useMutation: () => [mockGetCustodyRequest],
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
    Trans: ({i18nKey}: {i18nKey: string}) => <>{i18nKey}</>,
}))
jest.mock("react-admin", () => ({
    useGetOne: () => ({data: undefined}),
    useNotify: () => jest.fn(),
}))
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null}), {virtual: true})
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({trustee: "trustee-1", username: "trustee-1"}),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 1000},
    }),
}))
jest.mock("@mui/material", () => {
    const part = ({children}: {children?: React.ReactNode}) => <div>{children}</div>
    return {Alert: part, Checkbox: part, FormControlLabel: part, FormGroup: part, Typography: part}
})
jest.mock("@mui/icons-material/ArrowForwardIos", () => ({__esModule: true, default: () => null}))
jest.mock("@mui/icons-material/ArrowBackIos", () => ({__esModule: true, default: () => null}))
jest.mock("@mui/icons-material/Download", () => ({__esModule: true, default: () => null}))
jest.mock("@/components/styles/WizardStyles", () => {
    const part = ({
        children,
        onClick,
        disabled,
    }: {
        children?: React.ReactNode
        onClick?: () => void
        disabled?: boolean
    }) =>
        onClick ? (
            <button onClick={onClick} disabled={disabled}>
                {children}
            </button>
        ) : (
            <div>{children}</div>
        )
    return {WizardStyles: new Proxy({}, {get: () => part})}
})

const electionEvent = {id: "event-1"} as Sequent_Backend_Election_Event
const ceremony = {
    id: "ceremony-1",
    execution_status: "IN_PROGRESS",
    status: {
        public_key: "public-key",
        public_key_hash: "public-key-hash",
        logs: [],
        trustees: [{name: "trustee-1", status: TStatus.KEY_GENERATED}],
    },
} as unknown as Sequent_Backend_Keys_Ceremony
const sealing = {
    graphQLErrors: [
        {message: "Sealing", extensions: {code: ETrusteeKeysErrorCode.SealedKeysPending}},
    ],
}

afterEach(cleanup)

describe("DownloadStep", () => {
    it("drops a retried download that answers after the member left the step", async () => {
        jest.useFakeTimers()
        try {
            let answer: (value: unknown) => void = () => undefined
            mockGetCustodyRequest
                .mockRejectedValueOnce(sealing)
                .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
            const createObjectURL = jest.fn(() => "blob:custody")
            window.URL.createObjectURL = createObjectURL
            window.URL.revokeObjectURL = jest.fn()
            const {unmount} = render(
                <DownloadStep
                    electionEvent={electionEvent}
                    currentCeremony={ceremony}
                    goNext={jest.fn()}
                    goBack={jest.fn()}
                />
            )
            await act(async () => {
                fireEvent.click(screen.getByText("keysGeneration.downloadStep.downloadButton"))
            })
            await act(() => jest.advanceTimersByTimeAsync(3000))
            expect(mockGetCustodyRequest).toHaveBeenCalledTimes(2)
            unmount()
            await act(async () =>
                answer({data: {get_custody_request: {custody_request_json: "{}"}}})
            )
            expect(createObjectURL).not.toHaveBeenCalled()
        } finally {
            jest.useRealTimers()
        }
    })
})
