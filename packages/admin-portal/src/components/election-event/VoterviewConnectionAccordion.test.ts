// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EVoterviewTransportPolicy} from "@/queries/VoterviewConnection"
import {validateVoterviewConnection, VoterviewConnectionForm} from "./voterviewConnectionValidation"

const connection: VoterviewConnectionForm = {
    url: "https://voterview.example/mvv",
    usr: "voterview-user",
    psw: "voterview-password",
    transport_policy: EVoterviewTransportPolicy.HTTPS_ONLY,
}

describe("validateVoterviewConnection", () => {
    it("accepts a complete https connection", () => {
        expect(validateVoterviewConnection(connection)).toBeUndefined()
    })

    it.each(["url", "usr", "psw"])("requires %s", (field) => {
        expect(validateVoterviewConnection({...connection, [field]: " "})).toBe("fieldsRequired")
    })

    it("accepts http only when it is allowed", () => {
        const plaintext = {...connection, url: "http://voterview.example/mvv"}

        expect(validateVoterviewConnection(plaintext)).toBe("httpsRequired")
        expect(
            validateVoterviewConnection({
                ...plaintext,
                transport_policy: EVoterviewTransportPolicy.ALLOW_PLAINTEXT,
            })
        ).toBeUndefined()
    })

    it.each(["not a url", "ftp://voterview.example/mvv"])("refuses %s", (url) => {
        expect(
            validateVoterviewConnection({
                ...connection,
                url,
                transport_policy: EVoterviewTransportPolicy.ALLOW_PLAINTEXT,
            })
        ).toBe("invalidUrl")
    })
})
