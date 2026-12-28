// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import i18next from "i18next"
import {ApolloError} from "@apollo/client"
import {GraphQLError} from "graphql"
import {EHelpdeskIssueFilter, EHelpdeskIssueStatus, HELPDESK_CATEGORY_MAX_LENGTH} from "../types"
import {
    emptyHelpdeskIssueForm,
    helpdeskFailure,
    helpdeskIssueInput,
    helpdeskNextStatuses,
    helpdeskStatusFilter,
    isHelpdeskCategoryValid,
} from "./helpdesk"
import en from "../../../translations/en"

const POSTS = [
    {key: "post-madrid", label: "Madrid", region: "North"},
    {key: "post-paris", label: "Paris", region: "South"},
    {key: "post-lima", label: "Lima"},
]

const refused = (code: string, extensions: Record<string, unknown> = {}) =>
    new ApolloError({
        graphQLErrors: [new GraphQLError(`Refused: ${code}`, {extensions: {...extensions, code}})],
    })

describe("helpdeskNextStatuses", () => {
    it("moves an open issue on, and a resolved one back", () => {
        expect(helpdeskNextStatuses(EHelpdeskIssueStatus.OPEN)).toEqual([
            EHelpdeskIssueStatus.IN_PROGRESS,
            EHelpdeskIssueStatus.RESOLVED,
        ])
        expect(helpdeskNextStatuses(EHelpdeskIssueStatus.IN_PROGRESS)).toEqual([
            EHelpdeskIssueStatus.RESOLVED,
        ])
        expect(helpdeskNextStatuses(EHelpdeskIssueStatus.RESOLVED)).toEqual([
            EHelpdeskIssueStatus.OPEN,
        ])
    })

    it("offers nothing for a status this build does not know", () => {
        expect(helpdeskNextStatuses("ESCALATED")).toEqual([])
        expect(helpdeskNextStatuses("")).toEqual([])
        expect(helpdeskNextStatuses("toString")).toEqual([])
    })
})

describe("helpdeskStatusFilter", () => {
    it("asks for every issue, the pending ones or the resolved ones", () => {
        expect(helpdeskStatusFilter(EHelpdeskIssueFilter.ALL)).toBeNull()
        expect(helpdeskStatusFilter(EHelpdeskIssueFilter.PENDING)).toBe("PENDING")
        expect(helpdeskStatusFilter(EHelpdeskIssueFilter.RESOLVED)).toBe(
            EHelpdeskIssueStatus.RESOLVED
        )
    })
})

describe("emptyHelpdeskIssueForm", () => {
    it("starts open, with no Post", () => {
        expect(emptyHelpdeskIssueForm(POSTS)).toEqual({
            postId: "",
            region: "",
            category: "",
            reference: "",
            status: EHelpdeskIssueStatus.OPEN,
        })
    })

    it("takes the pinned Post and its region", () => {
        expect(emptyHelpdeskIssueForm(POSTS, "post-paris")).toEqual(
            expect.objectContaining({postId: "post-paris", region: "South"})
        )
    })

    it("keeps a pinned Post it has no region for", () => {
        expect(emptyHelpdeskIssueForm(POSTS, "post-lima")).toEqual(
            expect.objectContaining({postId: "post-lima", region: ""})
        )
        expect(emptyHelpdeskIssueForm(POSTS, "post-unknown")).toEqual(
            expect.objectContaining({postId: "post-unknown", region: ""})
        )
    })
})

describe("isHelpdeskCategoryValid", () => {
    it("requires a category", () => {
        expect(isHelpdeskCategoryValid("Sign-in")).toBe(true)
        expect(isHelpdeskCategoryValid("")).toBe(false)
        expect(isHelpdeskCategoryValid("   ")).toBe(false)
    })

    it("accepts at most 100 characters once trimmed", () => {
        const longest = "x".repeat(HELPDESK_CATEGORY_MAX_LENGTH)
        expect(isHelpdeskCategoryValid(longest)).toBe(true)
        expect(isHelpdeskCategoryValid(`  ${longest}  `)).toBe(true)
        expect(isHelpdeskCategoryValid(`${longest}x`)).toBe(false)
    })
})

describe("helpdeskIssueInput", () => {
    it("sends what was typed, trimmed", () => {
        expect(
            helpdeskIssueInput({
                postId: "post-madrid",
                region: "North",
                category: "  One-time code not received ",
                reference: " HD-1042 ",
                status: EHelpdeskIssueStatus.IN_PROGRESS,
            })
        ).toEqual({
            category: "One-time code not received",
            status: EHelpdeskIssueStatus.IN_PROGRESS,
            post_id: "post-madrid",
            region: "North",
            external_id: "HD-1042",
        })
    })

    it("leaves out what was left empty", () => {
        expect(
            helpdeskIssueInput({
                postId: "",
                region: "",
                category: "Question",
                reference: "   ",
                status: EHelpdeskIssueStatus.OPEN,
            })
        ).toEqual({category: "Question", status: EHelpdeskIssueStatus.OPEN})
    })
})

describe("helpdeskFailure", () => {
    let t: typeof i18next.t
    beforeAll(async () => {
        const instance = i18next.createInstance()
        await instance.init({
            lng: "en",
            resources: {en: {translation: en.translations}},
            interpolation: {escapeValue: false},
        })
        t = instance.t
    })

    it("says which values were not accepted", () => {
        const error = refused("MONITORING_INVALID", {
            problems: [
                {
                    code: "UNKNOWN_POST",
                    path: "issues[0].post_id",
                    message: "The Post is not one of the event's.",
                },
            ],
        })
        expect(helpdeskFailure(error, t)).toBe(
            "Some of the issue's values are not accepted. The Post is not one of the event's."
        )
    })

    it("words a refusal without problems", () => {
        expect(helpdeskFailure(refused("MONITORING_INVALID"), t)).toBe(
            "Some of the issue's values are not accepted."
        )
    })

    it("words other refusals as the monitoring errors do", () => {
        expect(helpdeskFailure(refused("MONITORING_NOT_FOUND"), t)).toBe(
            t("monitoring.errors.notFound")
        )
        expect(helpdeskFailure(new Error("offline"), t)).toBe(t("monitoring.errors.unknown"))
    })
})
