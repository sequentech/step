// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import cat from "@/translations/cat"
import en from "@/translations/en"
import es from "@/translations/es"
import eu from "@/translations/eu"
import fr from "@/translations/fr"
import gl from "@/translations/gl"
import nl from "@/translations/nl"
import tl from "@/translations/tl"
import {
    ELogListLayout,
    EVENT_LOG_STATEMENT_KINDS,
    STATEMENT_KINDS_NAMED_WITH_THEIR_KIND,
    TENANT_LOG_STATEMENT_KINDS,
    logListLayout,
    statementKindOptionName,
} from "./logScope"

describe("the layout a log list takes from its own width", () => {
    it.each([
        [null, ELogListLayout.WIDE],
        [1920, ELogListLayout.WIDE],
        [1500, ELogListLayout.WIDE],
        [1499, ELogListLayout.MEDIUM],
        [1118, ELogListLayout.MEDIUM],
        [1000, ELogListLayout.MEDIUM],
        [999, ELogListLayout.COMPACT],
        [360, ELogListLayout.COMPACT],
        [0, ELogListLayout.COMPACT],
    ])("at %s px is %s", (width, layout) => {
        expect(logListLayout(width)).toBe(layout)
    })
})

it("names the statement kinds of the tenant log once each", () => {
    expect(new Set(TENANT_LOG_STATEMENT_KINDS).size).toBe(TENANT_LOG_STATEMENT_KINDS.length)
    expect(TENANT_LOG_STATEMENT_KINDS).toContain("AdminChange")
    expect(TENANT_LOG_STATEMENT_KINDS).toContain("KeycloakUserEvent")
    // The requests Harvest records outside an election event.
    expect(TENANT_LOG_STATEMENT_KINDS).toContain("TenantAdminAction")
})

describe("the Statement kind filter's option names", () => {
    const names = (language: {translations: object}) =>
        (
            language.translations as unknown as {
                logsScreen: {statementKind: Record<string, string>}
            }
        ).logsScreen.statementKind

    it.each([
        ["en", en, "Signing request signed (SigningRequestSigned)"],
        ["cat", cat, "Sol·licitud de signatura signada (SigningRequestSigned)"],
        ["es", es, "Solicitud de firma firmada (SigningRequestSigned)"],
        ["eu", eu, "Sinadura-eskaera sinatuta (SigningRequestSigned)"],
        ["fr", fr, "Demande de signature signée (SigningRequestSigned)"],
        ["gl", gl, "Solicitude de sinatura asinada (SigningRequestSigned)"],
        ["nl", nl, "Ondertekeningsverzoek ondertekend (SigningRequestSigned)"],
        ["tl", tl, "Nilagdaan ang kahilingan sa paglagda (SigningRequestSigned)"],
    ])("show the signing request's kind as the list prints it, in %s", (_, language, shown) => {
        const kind = "SigningRequestSigned"
        expect(statementKindOptionName(kind, names(language)[kind])).toBe(shown)
    })

    it("list the signed request once, among the other signing requests, in en", () => {
        // As the filter builds its menu: every kind by its option name, sorted.
        const options = EVENT_LOG_STATEMENT_KINDS.map((kind) =>
            statementKindOptionName(kind, names(en)[kind])
        ).sort((a, b) => a.localeCompare(b))
        expect(options.filter((name) => name.startsWith("Signing request "))).toEqual([
            "Signing request cancelled",
            "Signing request created",
            "Signing request expired",
            "Signing request signed (SigningRequestSigned)",
        ])
        expect(options.filter((name) => name.includes("SigningRequestSigned"))).toHaveLength(1)
        expect(options.filter((name) => /approval signed/i.test(name))).toEqual([])
    })

    it("keep every other kind's translated name as it is", () => {
        expect(STATEMENT_KINDS_NAMED_WITH_THEIR_KIND).toEqual(["SigningRequestSigned"])
        for (const kind of EVENT_LOG_STATEMENT_KINDS) {
            if (kind === "SigningRequestSigned") continue
            expect(statementKindOptionName(kind, names(en)[kind])).toBe(names(en)[kind])
        }
    })
})
