/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {cleanup, fireEvent, render, screen} from "@testing-library/react"
import {Sequent_Backend_Keys_Ceremony} from "@/gql/graphql"
import {IKeysCeremonyTrustee, IKeysCeremonyTrusteeStatus as TStatus} from "@/services/KeyCeremony"
import {ETrusteeKeysCustody} from "@/types/ceremonies"
import {StartStep} from "./StartStep"

const TRUSTEE_NAME = "trustee-1"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
    Trans: ({i18nKey}: {i18nKey: string}) => <>{i18nKey}</>,
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({trustee: "trustee-1", username: "trustee-1"}),
}))
jest.mock("@mui/material", () => ({
    Typography: ({children}: {children: React.ReactNode}) => <div>{children}</div>,
}))
jest.mock("@mui/icons-material/ArrowForwardIos", () => ({__esModule: true, default: () => null}))
jest.mock("@mui/icons-material/ArrowBackIos", () => ({__esModule: true, default: () => null}))
jest.mock("@/components/styles/WizardStyles", () => {
    const part =
        (Tag: "div" | "h4" | "ol" | "li" | "button") =>
        ({children, onClick}: {children?: React.ReactNode; onClick?: () => void}) => (
            <Tag onClick={onClick}>{children}</Tag>
        )
    return {
        WizardStyles: {
            ContentBox: part("div"),
            StepHeader: part("h4"),
            MainContent: part("div"),
            OrderedList: part("ol"),
            ListItem: part("li"),
            Toolbar: part("div"),
            BackButton: part("button"),
            NextButton: part("button"),
        },
    }
})

const CUSTODY_FILE_STEPS = [
    "keysGeneration.startStep.one",
    "keysGeneration.startStep.two",
    "keysGeneration.startStep.three",
]
const SEALED_KEYS_FILE_STEPS = [
    "keysGeneration.startStep.one",
    "keysGeneration.startStep.sealedTwo",
    "keysGeneration.startStep.sealedThree",
]

const buildCeremony = (trustees: Array<IKeysCeremonyTrustee>): Sequent_Backend_Keys_Ceremony =>
    ({
        id: "ceremony-1",
        execution_status: "IN_PROGRESS",
        status: {public_key: "public-key", public_key_hash: "public-key-hash", logs: [], trustees},
    }) as unknown as Sequent_Backend_Keys_Ceremony

const renderStep = (trustees: Array<IKeysCeremonyTrustee>) => {
    const goNext = jest.fn()
    const goBack = jest.fn()
    render(<StartStep currentCeremony={buildCeremony(trustees)} goNext={goNext} goBack={goBack} />)
    return {goNext, goBack}
}

const listedSteps = () => screen.getAllByRole("listitem").map((item) => item.textContent)

afterEach(cleanup)

describe("StartStep", () => {
    it("lists the custody file steps with a new sign-in for a trustee whose keys are sealed", () => {
        renderStep([
            {
                name: TRUSTEE_NAME,
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
            {
                name: "trustee-2",
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
        ])

        expect(screen.getByRole("heading").textContent).toBe("keysGeneration.startStep.title")
        expect(listedSteps()).toEqual(SEALED_KEYS_FILE_STEPS)
    })

    it.each<[string, ETrusteeKeysCustody | undefined]>([
        ["a self-held trustee", ETrusteeKeysCustody.SELF_HELD],
        ["a trustee without a custody marker", undefined],
    ])("lists the custody file steps for %s", (_, keysCustody) => {
        renderStep([{name: TRUSTEE_NAME, status: TStatus.KEY_GENERATED, keys_custody: keysCustody}])

        expect(screen.getByRole("heading").textContent).toBe("keysGeneration.startStep.title")
        expect(listedSteps()).toEqual(CUSTODY_FILE_STEPS)
    })

    it("lists the custody file steps when only another trustee's keys are sealed", () => {
        renderStep([
            {name: TRUSTEE_NAME, status: TStatus.KEY_GENERATED},
            {
                name: "trustee-2",
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
        ])

        expect(listedSteps()).toEqual(CUSTODY_FILE_STEPS)
    })

    it("lists the custody file steps when the signed-in trustee is not in the ceremony", () => {
        renderStep([
            {
                name: "trustee-2",
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
        ])

        expect(listedSteps()).toEqual(CUSTODY_FILE_STEPS)
    })

    it("goes on with Next and back with Back", () => {
        const {goNext, goBack} = renderStep([
            {
                name: TRUSTEE_NAME,
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
        ])

        fireEvent.click(screen.getByRole("button", {name: "common.label.next"}))
        expect(goNext).toHaveBeenCalledTimes(1)
        expect(goBack).not.toHaveBeenCalled()

        fireEvent.click(screen.getByRole("button", {name: "common.label.back"}))
        expect(goBack).toHaveBeenCalledTimes(1)
        expect(goNext).toHaveBeenCalledTimes(1)
    })
})
