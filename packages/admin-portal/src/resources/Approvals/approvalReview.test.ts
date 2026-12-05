// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import i18next from "i18next"
import en from "@/translations/en"
import {IApplicationsStatus} from "@/types/applications"
import {EFieldMatch, EIdentityMethod, Translate, humanizeField} from "./approvalMatrix"
import {
    ENoMatchingVoterPolicy,
    ERegistryChange,
    IApplication,
    IRegistryVoter,
    enrolledAttributes,
    firstNameOnlyText,
    middleNameNotChecked,
    middleNameNotRead,
    applicantNameWithMiddle,
    matchedVoterId,
    middleNameOcrTier,
    foldMiddleName,
    sameMiddleName,
    noMatchingVoterPolicy,
    recordedOutcome,
    registryChange,
    sentToPersonByPolicy,
    voterEdit,
    applicantData,
    applicantName,
    candidateFilters,
    closestCandidates,
    comparable,
    compareWithVoter,
    decidedBy,
    decisionDetails,
    differenceText,
    differingFields,
    displayValue,
    enrolledVoterId,
    enrollmentSummary,
    initials,
    isAlreadyEnrolled,
    jointNames,
    joinList,
    listAnnotation,
    rankCandidates,
    sameValue,
    searchFilters,
    voterName,
    voterNameAndUsername,
    voterValue,
    waitingTime,
} from "./approvalReview"

const FIELDS = ["firstName", "middleName", "lastName", "dateOfBirth", "embassy"]

const decision = (
    fields: Record<string, string>,
    extra: Record<string, unknown> = {},
    inputs: Record<string, unknown> = {}
) => ({
    matrix_version: 1,
    rule: 5,
    conditions: {differing: "exactly_1", fields: {embassy: "MATCHES"}},
    inputs: {identity: "VERIFIED", voter_found: true, already_enrolled: false, fields, ...inputs},
    ...extra,
})

const application = (overrides: Partial<IApplication> = {}): IApplication => ({
    status: IApplicationsStatus.PENDING,
    created_at: "2028-04-13T03:41:00Z",
    applicant_data: {
        "firstName": "JUAN CARLOS",
        "middleName": "",
        "lastName": "DELA CRUZ",
        "dateOfBirth": "1990-01-01",
        "embassy": "Tokyo PE",
        "email": "jc.delacruz@example.com",
        "sequent.read-only.id-card-type": "philippinePassport",
    },
    annotations: {
        "search-attributes": "firstName, middleName,lastName,dateOfBirth,embassy",
        "unset-attributes": "email",
        "decision": decision({
            firstName: "DIFFERS",
            middleName: "MATCHES",
            lastName: "MATCHES",
            dateOfBirth: "MATCHES",
            embassy: "MATCHES",
        }),
    },
    ...overrides,
})

const voter = (overrides: Partial<IRegistryVoter> = {}): IRegistryVoter => ({
    id: "voter-1",
    username: "juan.delacruz",
    first_name: "Juan",
    last_name: "Dela Cruz",
    email: null,
    attributes: {dateOfBirth: ["1990-01-01"], embassy: ["Tokyo PE"]},
    ...overrides,
})

let t: Translate

beforeAll(async () => {
    const instance = i18next.createInstance()
    await instance.init({
        lng: "en",
        defaultNS: "translations",
        resources: {en},
        interpolation: {escapeValue: false},
    })
    t = (key, options) => instance.t(key, options ?? {})
})

describe("the applicant", () => {
    it("is named by the names on the enrollment", () => {
        expect(applicantName(application())).toBe("JUAN CARLOS DELA CRUZ")
        expect(
            applicantName({applicant_data: {firstName: "Ana", middleName: "M", lastName: "Li"}})
        ).toBe("Ana M Li")
        expect(applicantName({applicant_data: null})).toBe("")
    })

    it("reads answers as text", () => {
        expect(applicantData({applicant_data: {age: 34, name: " Ana ", extra: {a: 1}}})).toEqual({
            age: "34",
            name: "Ana",
            extra: "",
        })
        expect(applicantData({applicant_data: ["Ana"]})).toEqual({})
    })

    it("has the initials of the first and last word", () => {
        expect(initials("Juan Carlos Dela Cruz")).toBe("JC")
        expect(initials("ana")).toBe("A")
        expect(initials("  ")).toBe("")
    })

    it("lists a comma separated annotation", () => {
        expect(listAnnotation(application(), "search-attributes")).toEqual(FIELDS)
        expect(listAnnotation(application(), "missing")).toEqual([])
        expect(listAnnotation({annotations: null}, "search-attributes")).toEqual([])
    })
})

describe("the decision record", () => {
    it("is read from the annotations", () => {
        const details = decisionDetails(application())
        expect(details).toEqual({
            matrixVersion: 1,
            rule: 5,
            conditions: {differing: "exactly_1", fields: {embassy: "MATCHES"}},
            identity: EIdentityMethod.VERIFIED,
            voterFound: true,
            alreadyEnrolled: false,
            approvedVoters: 0,
            fields: {
                firstName: EFieldMatch.DIFFERS,
                middleName: EFieldMatch.MATCHES,
                lastName: EFieldMatch.MATCHES,
                dateOfBirth: EFieldMatch.MATCHES,
                embassy: EFieldMatch.MATCHES,
            },
        })
        expect(details && differingFields(details)).toEqual(["firstName"])
    })

    it("reads the last rule, a typed identity and unknown values", () => {
        const details = decisionDetails({
            annotations: {
                decision: {
                    matrix_version: 2,
                    rule: null,
                    accepted_candidates: 2,
                    inputs: {identity: "MANUAL_ENTRY", fields: {firstName: "SIMILAR"}},
                },
            },
        })
        expect(details).toEqual({
            matrixVersion: 2,
            rule: null,
            conditions: {},
            identity: EIdentityMethod.MANUAL_ENTRY,
            voterFound: false,
            alreadyEnrolled: false,
            approvedVoters: 2,
            fields: {},
        })
        expect(
            decisionDetails({annotations: {decision: {matrix_version: 1, inputs: {identity: "X"}}}})
                ?.identity
        ).toBeNull()
    })

    it.each([{}, {annotations: {}}, {annotations: {decision: {rule: 1}}}, {annotations: "x"}])(
        "has none for %j",
        (value) => {
            expect(decisionDetails(value)).toBeNull()
        }
    )

    it("names the officer who decided by hand", () => {
        expect(decidedBy({annotations: {verified_by: "ana"}})).toBe("ana")
        expect(decidedBy(application())).toBe("")
    })
})

describe("what happened", () => {
    const summary = (value: IApplication) => enrollmentSummary(value, t, humanizeField)

    it("says which details differ from the registry", () => {
        expect(summary(application())).toEqual({
            headline: "First name differs from the registry",
            detail: "ID scan verified",
        })
        const two = application({
            annotations: {decision: decision({dateOfBirth: "DIFFERS", embassy: "DIFFERS"})},
        })
        expect(summary(two).headline).toBe("Date of birth and embassy differ from the registry")
    })

    it("says that the details were typed by hand", () => {
        const typed = application({
            annotations: {
                decision: decision({firstName: "MATCHES"}, {}, {identity: "MANUAL_ENTRY"}),
            },
        })
        expect(summary(typed)).toEqual({
            headline: "Details typed by hand, not read from an ID scan",
            detail: "Needs a face-to-face check",
        })
    })

    it("says that no voter was found, or that everything matches", () => {
        const none = application({
            annotations: {decision: decision({}, {}, {voter_found: false, identity: null})},
        })
        expect(summary(none)).toEqual({headline: "No voter found in the registry", detail: ""})
        const all = application({annotations: {decision: decision({firstName: "MATCHES"})}})
        expect(summary(all).headline).toBe("All details match the registry")
    })

    it("falls back for an application without a decision record", () => {
        expect(summary(application({annotations: {}}))).toEqual({
            headline: "Waiting for a person to decide",
            detail: "",
        })
    })

    it("says who approved or rejected", () => {
        const accepted = application({status: IApplicationsStatus.ACCEPTED})
        expect(summary(accepted)).toEqual({
            headline: "Approved automatically",
            detail: "First name differs from the registry",
        })
        expect(summary({...accepted, annotations: {verified_by: "ana"}}).headline).toBe(
            "Approved by ana"
        )
        const rejected = application({status: IApplicationsStatus.REJECTED})
        expect(summary(rejected).headline).toBe("Rejected automatically")
        expect(summary({...rejected, annotations: {verified_by: "ana"}})).toEqual({
            headline: "Rejected by ana",
            detail: "",
        })
    })

    it("joins lists with a last and", () => {
        expect(joinList([], t)).toBe("")
        expect(joinList(["a"], t)).toBe("a")
        expect(joinList(["a", "b", "c"], t)).toBe("a, b and c")
    })
})

describe("waitingTime", () => {
    const now = new Date("2028-04-13T06:41:00Z")

    it.each([
        ["2028-04-13T06:40:50Z", "1 minute"],
        ["2028-04-13T06:11:00Z", "30 minutes"],
        ["2028-04-13T05:41:00Z", "1 hour"],
        ["2028-04-13T03:41:00Z", "3 hours"],
        ["2028-04-12T06:41:00Z", "1 day"],
        ["2028-04-04T03:00:00Z", "9 days"],
        ["2028-04-14T03:00:00Z", "1 minute"],
    ])("of %s is %s", (createdAt, expected) => {
        expect(waitingTime(createdAt, now, t)).toBe(expected)
    })

    it("is empty without a date", () => {
        expect(waitingTime(null, now, t)).toBe("")
        expect(waitingTime("soon", now, t)).toBe("")
    })
})

describe("comparing with a registry voter", () => {
    it("ignores capital letters, accents, hyphens and periods", () => {
        expect(comparable("  Peña-Nieto  Jr. ")).toBe("pena nieto jr")
        expect(sameValue("DELA CRUZ", "Dela  Cruz")).toBe(true)
        expect(sameValue("Juan Carlos", "Juan")).toBe(false)
    })

    it("reads a voter's names and attributes", () => {
        expect(voterValue(voter(), "firstName")).toBe("Juan")
        expect(voterValue(voter(), "embassy")).toBe("Tokyo PE")
        expect(voterValue(voter({attributes: {embassy: "Dubai"}}), "embassy")).toBe("Dubai")
        expect(voterValue(voter({attributes: null}), "embassy")).toBe("")
        expect(voterValue(voter(), "email")).toBe("")
    })

    it("compares each field", () => {
        expect(compareWithVoter(application(), voter(), FIELDS)).toEqual([
            {
                fields: ["firstName", "middleName"],
                enrollment: "JUAN CARLOS",
                registry: "Juan",
                same: false,
            },
            {fields: ["lastName"], enrollment: "DELA CRUZ", registry: "Dela Cruz", same: true},
            {fields: ["dateOfBirth"], enrollment: "1990-01-01", registry: "1990-01-01", same: true},
            {fields: ["embassy"], enrollment: "Tokyo PE", registry: "Tokyo PE", same: true},
        ])
    })

    it("compares first and middle name together for a driver's license", () => {
        const license = application({
            applicant_data: {
                "firstName": "Juan",
                "middleName": "Carlos",
                "lastName": "Cruz",
                "sequent.read-only.id-card-type": "driversLicense",
            },
        })
        const registered = voter({
            first_name: "Juan Carlos",
            last_name: "Cruz",
            attributes: {middleName: [""]},
        })
        expect(
            compareWithVoter(license, registered, ["firstName", "middleName", "lastName"])
        ).toEqual([
            {
                fields: ["firstName", "middleName"],
                enrollment: "Juan Carlos",
                registry: "Juan Carlos",
                same: true,
            },
            {fields: ["lastName"], enrollment: "Cruz", registry: "Cruz", same: true},
        ])
        expect(compareWithVoter(license, registered, ["middleName"])).toEqual([
            {fields: ["middleName"], enrollment: "Carlos", registry: "", same: false},
        ])
    })

    it("compares a passport's given names with the first and middle name", () => {
        // The passport reader gives the given names of the machine-readable
        // zone in the first name: here, the middle name is among them.
        const passport = application()
        const registered = voter({first_name: "Juan", attributes: {middleName: ["Carlos"]}})
        expect(compareWithVoter(passport, registered, ["firstName", "middleName"])).toEqual([
            {
                fields: ["firstName", "middleName"],
                enrollment: "JUAN CARLOS",
                registry: "Juan Carlos",
                same: true,
            },
        ])
        expect(jointNames(applicantData(passport))).toBe(true)
        // A middle name typed apart is compared apart.
        const typed = application({
            applicant_data: {
                "firstName": "Juan",
                "middleName": "Carlos",
                "sequent.read-only.id-card-type": "philippinePassport",
            },
        })
        expect(jointNames(applicantData(typed))).toBe(false)
        expect(compareWithVoter(typed, registered, ["firstName", "middleName"])).toEqual([
            {fields: ["firstName"], enrollment: "Juan", registry: "Juan", same: true},
            {fields: ["middleName"], enrollment: "Carlos", registry: "Carlos", same: true},
        ])
        expect(jointNames({"sequent.read-only.id-card-type": "philSysID"})).toBe(false)
    })

    it("matches a passport that leaves the middle name out with the first name", () => {
        // A Philippine passport's machine-readable zone has no middle name.
        const passport = application()
        const registered = voter({first_name: "Juan Carlos", attributes: {middleName: ["Santos"]}})
        expect(compareWithVoter(passport, registered, ["firstName", "middleName"])).toEqual([
            {
                fields: ["firstName", "middleName"],
                enrollment: "JUAN CARLOS",
                registry: "Juan Carlos Santos",
                same: true,
            },
        ])
        // Part of the first name, or another middle name, isn't the voter's.
        const other = voter({first_name: "Juan Carlos Maria", attributes: {middleName: ["Santos"]}})
        expect(compareWithVoter(passport, other, ["firstName", "middleName"])[0].same).toBe(false)
        const reyes = application({
            applicant_data: {
                "firstName": "JUAN CARLOS REYES",
                "sequent.read-only.id-card-type": "philippinePassport",
            },
        })
        expect(compareWithVoter(reyes, registered, ["firstName", "middleName"])[0].same).toBe(false)
        // The other documents that give the names together carry the middle name.
        const license = application({
            applicant_data: {
                "firstName": "JUAN CARLOS",
                "sequent.read-only.id-card-type": "driversLicense",
            },
        })
        expect(compareWithVoter(license, registered, ["firstName", "middleName"])[0].same).toBe(
            false
        )
    })

    it("knows an enrolled voter by the attributes enrolling sets", () => {
        expect(isAlreadyEnrolled(voter(), ["email"])).toBe(false)
        expect(isAlreadyEnrolled(voter({email: "juan@example.com"}), ["email"])).toBe(true)
        expect(isAlreadyEnrolled(voter({email: "juan@example.com"}), [])).toBe(false)
    })

    it("ranks the voters, the closest first, the enrolled last and each once", () => {
        const far = voter({id: "voter-2", first_name: "Juan Santos", attributes: {}})
        const enrolled = voter({id: "voter-3", first_name: "JUAN CARLOS", email: "j@example.com"})
        const ranked = rankCandidates(
            application(),
            [far, voter(), voter(), enrolled, voter({id: null})],
            FIELDS,
            ["email"]
        )
        expect(ranked.map((candidate) => [candidate.voter.id, candidate.matching])).toEqual([
            ["voter-1", 3],
            ["voter-2", 1],
            ["voter-3", 4],
        ])
        expect(ranked.map((candidate) => candidate.alreadyEnrolled)).toEqual([false, false, true])
    })

    it("names a voter", () => {
        expect(voterName(voter({attributes: {middleName: ["Santos"]}}))).toBe(
            "Juan Santos Dela Cruz"
        )
        expect(voterName({username: "voter7"})).toBe("voter7")
    })

    it("names a voter with their username, once", () => {
        expect(voterNameAndUsername(voter())).toBe("Juan Dela Cruz (juan.delacruz)")
        expect(voterNameAndUsername({username: "voter7"})).toBe("voter7")
        expect(voterNameAndUsername(voter({username: null}))).toBe("Juan Dela Cruz")
    })

    it("says how a detail differs", () => {
        const [first] = compareWithVoter(application(), voter(), FIELDS)
        expect(differenceText(first, t, humanizeField)).toBe(
            "the first name and middle name is “JUAN CARLOS” on the enrollment and “Juan” in the registry"
        )
        expect(
            differenceText(
                {fields: ["firstName", "middleName"], enrollment: "", registry: "Ana", same: false},
                t,
                humanizeField
            )
        ).toBe("the first name and middle name is “—” on the enrollment and “Ana” in the registry")
    })
})

describe("enrolledVoterId", () => {
    it("is the voter an approved application was stored under", () => {
        expect(enrolledVoterId({status: "accepted", applicant_id: "voter-1"})).toBe("voter-1")
        expect(enrolledVoterId({status: "ACCEPTED", applicant_id: " voter-1 "})).toBe("voter-1")
    })

    it("is no voter before an approval stored one", () => {
        expect(enrolledVoterId({status: "pending", applicant_id: "voter-1"})).toBeNull()
        expect(enrolledVoterId({status: "rejected", applicant_id: "voter-1"})).toBeNull()
        expect(enrolledVoterId({status: null, applicant_id: "voter-1"})).toBeNull()
        expect(enrolledVoterId({status: "accepted", applicant_id: "null"})).toBeNull()
        expect(enrolledVoterId({status: "accepted", applicant_id: ""})).toBeNull()
        expect(enrolledVoterId({status: "accepted"})).toBeNull()
    })
})

describe("displayValue", () => {
    it("writes a date the way people read it", () => {
        expect(displayValue("1990-01-01", "en-GB")).toBe("1 Jan 1990")
        expect(displayValue("1988-03-12", "en-GB")).toBe("12 Mar 1988")
    })

    it("keeps other values, and marks a missing one", () => {
        expect(displayValue("Tokyo PE", "en-GB")).toBe("Tokyo PE")
        expect(displayValue("1990-13-45", "en-GB")).toBe("1990-13-45")
        expect(displayValue("", "en-GB")).toBe("—")
    })
})

describe("registry lookups", () => {
    it("look for every compared detail, and for all but one", () => {
        const filters = candidateFilters(application(), FIELDS)
        expect(filters).toHaveLength(5)
        expect(filters[0]).toEqual({
            first_name: {IsLike: "JUAN CARLOS"},
            last_name: {IsLike: "DELA CRUZ"},
            attributes: {dateOfBirth: "1990-01-01", embassy: "Tokyo PE"},
        })
        expect(filters[1]).toEqual({
            last_name: {IsLike: "DELA CRUZ"},
            attributes: {dateOfBirth: "1990-01-01", embassy: "Tokyo PE"},
        })
        expect(filters[4]).toEqual({
            first_name: {IsLike: "JUAN CARLOS"},
            last_name: {IsLike: "DELA CRUZ"},
            attributes: {dateOfBirth: "1990-01-01"},
        })
    })

    it("skip the lookup without any detail", () => {
        expect(candidateFilters(application(), ["firstName"])).toEqual([
            {first_name: {IsLike: "JUAN CARLOS"}},
        ])
        expect(candidateFilters({applicant_data: {}}, FIELDS)).toEqual([])
    })

    it("search by first name, last name and email", () => {
        expect(searchFilters("  ")).toEqual([])
        expect(searchFilters("cruz")).toEqual([
            {first_name: {IsLike: "cruz"}},
            {last_name: {IsLike: "cruz"}},
            {email: {IsLike: "cruz"}},
        ])
        expect(searchFilters("Juan Dela Cruz").slice(3)).toEqual([
            {first_name: {IsLike: "Juan Dela"}, last_name: {IsLike: "Cruz"}},
            {first_name: {IsLike: "Juan"}, last_name: {IsLike: "Dela Cruz"}},
        ])
    })
})

/** The reference case: no voter matched, the rules rejected it and the event's policy kept it. */
const noVoterApplication = (overrides: Partial<IApplication> = {}): IApplication =>
    application({
        annotations: {
            "search-attributes": "firstName,middleName,lastName,dateOfBirth,embassy",
            "unset-attributes": "email",
            "no-matching-voter-policy": "PENDING_APPROVAL",
            "decision": {
                matrix_version: 1,
                rule: null,
                decision: "REJECTED",
                // As Windmill serializes ApplicationRejectReason::NO_VOTER.
                reason: "NO_VOTER",
                inputs: {identity: "VERIFIED", voter_found: false, already_enrolled: false},
                candidates: 0,
                accepted_candidates: 0,
            },
        },
        ...overrides,
    })

describe("the recorded outcome", () => {
    it("reads what the rules decided and the event's policy", () => {
        expect(recordedOutcome(noVoterApplication())).toEqual({
            decision: IApplicationsStatus.REJECTED,
            reason: "NO_VOTER",
            policy: ENoMatchingVoterPolicy.PENDING_APPROVAL,
        })
        expect(noMatchingVoterPolicy(application())).toBeNull()
        expect(recordedOutcome({annotations: {}})).toBeNull()
    })

    it("knows that the policy, not the rules, sent a rejected enrollment to a person", () => {
        expect(sentToPersonByPolicy(noVoterApplication())).toBe(true)
        // Rejected, as the rules decided.
        expect(sentToPersonByPolicy(noVoterApplication({status: "REJECTED"}))).toBe(false)
        // The rules asked for a person themselves.
        expect(sentToPersonByPolicy(application())).toBe(false)
    })

    it("claims no policy override without the reason and the policy Windmill requires", () => {
        const withRecord = (reason: unknown, policy: unknown): IApplication => {
            const base = noVoterApplication()
            const notes = base.annotations as Record<string, Record<string, unknown>>
            return {
                ...base,
                annotations: {
                    ...notes,
                    "no-matching-voter-policy": policy,
                    "decision": {...notes.decision, reason},
                },
            }
        }
        expect(sentToPersonByPolicy(withRecord("NO_VOTER", "PENDING_APPROVAL"))).toBe(true)
        // Pending although rejected for another reason: not the policy's doing.
        const otherReason = withRecord("IDENTITY_NOT_VERIFIED", "PENDING_APPROVAL")
        expect(sentToPersonByPolicy(otherReason)).toBe(false)
        expect(sentToPersonByPolicy(withRecord(null, "PENDING_APPROVAL"))).toBe(false)
        // No stored policy, or a policy that rejects.
        expect(sentToPersonByPolicy(withRecord("NO_VOTER", undefined))).toBe(false)
        expect(sentToPersonByPolicy(withRecord("NO_VOTER", "REJECT"))).toBe(false)
    })

    it("states the real reason in the banner, not that the rules ask a person", () => {
        expect(t("approvalsScreen.review.why.policyNoVoter")).toBe(
            "The rules rejected this (no matching voter). This event's policy sends such " +
                "enrollments to a person."
        )
        expect(t("approvalsScreen.review.why.noVoter")).not.toMatch(/ask a person/)
    })
})

describe("the registry now against the recorded comparison", () => {
    const passport = noVoterApplication({
        applicant_data: {
            "firstName": "ANA MARIA",
            "lastName": "REYES",
            "dateOfBirth": "1990-01-01",
            "embassy": "Bangkok PCG",
            "sequent.read-only.id-card-type": "philippinePassport",
        },
    })
    const edited = voter({
        id: "ert-bangkok-01",
        username: "ert-bangkok-01",
        first_name: "Ana Maria",
        last_name: "Reyes",
        email: "ana@example.com",
        attributes: {
            dateOfBirth: ["1990-01-01"],
            embassy: ["Bangkok PCG"],
            middleName: ["Santos"],
        },
    })

    it("tells that a voter matches now although none did when the rules decided", () => {
        const decision = decisionDetails(passport)
        const candidates = rankCandidates(passport, [edited], FIELDS, ["email"])
        expect(candidates[0].matching).toBe(candidates[0].details.length)
        expect(registryChange(decision, candidates)).toEqual({
            change: ERegistryChange.NOW_MATCHES,
            voter: edited,
        })
        expect(t("approvalsScreen.review.registryChanged.title")).toBe(
            "The registry changed after this enrollment was decided"
        )
        // Nothing changed when the registry still has no matching voter.
        const far = voter({id: "voter-9", first_name: "Pedro"})
        expect(
            registryChange(decision, rankCandidates(passport, [far], FIELDS, ["email"]))
        ).toBeNull()
    })

    it("tells that the voter whose details all matched no longer does", () => {
        const matched = application({
            annotations: {
                decision: decision(
                    {firstName: "MATCHES", lastName: "MATCHES"},
                    {},
                    {already_enrolled: false}
                ),
            },
        })
        const differing = voter({first_name: "Pedro"})
        // The closest voter now is not named as the one that matched: the record
        // doesn't say which voter that was.
        expect(
            registryChange(
                decisionDetails(matched),
                rankCandidates(matched, [differing], ["firstName", "lastName"], [])
            )
        ).toEqual({change: ERegistryChange.NO_LONGER_MATCHES, voter: null})
    })

    it("compares every voter the lookup returned, not only the few shown", () => {
        const decision = decisionDetails(passport)
        // Five voters not yet enrolled, each one detail off, rank before the exact
        // match, who is already enrolled.
        const near = [1, 2, 3, 4, 5].map((n) =>
            voter({
                id: `near-${n}`,
                username: `near-${n}`,
                first_name: "Ana Maria",
                last_name: "Reyes",
                attributes: {dateOfBirth: [`1990-01-0${n + 1}`], embassy: ["Bangkok PCG"]},
            })
        )
        const voters = [...near, edited]
        const ranked = rankCandidates(passport, voters, FIELDS, ["email"])
        expect(ranked.map((candidate) => candidate.voter.id).indexOf(edited.id)).toBe(5)
        // Cut to five first, the exact match is gone.
        expect(registryChange(decision, ranked.slice(0, 5))).toBeNull()

        const compared = closestCandidates(passport, decision, voters, FIELDS, ["email"], 5)
        expect(compared.change).toEqual({change: ERegistryChange.NOW_MATCHES, voter: edited})
        expect(compared.changedNowEnrolled).toBe(true)
        // The voter the change names is listed with the five closest.
        expect(compared.shown.map((candidate) => candidate.voter.id)).toEqual([
            "near-1",
            "near-2",
            "near-3",
            "near-4",
            "near-5",
            edited.id,
        ])
        // Without a change, only the closest five are listed.
        const unchanged = closestCandidates(passport, decision, near, FIELDS, ["email"], 5)
        expect(unchanged.change).toBeNull()
        expect(unchanged.shown).toHaveLength(5)
    })

    it("claims no exact match only for what the current lookup returned", () => {
        expect(
            t("approvalsScreen.review.registryChanged.NO_LONGER_MATCHES", {context: "unknown"})
        ).toBe(
            "The current registry lookup returned no voter with every compared detail of this enrollment."
        )
    })

    it("names why a voter is already enrolled", () => {
        expect(enrolledAttributes(edited, ["email", "phone"])).toEqual(["email"])
        expect(enrolledAttributes(voter(), ["email"])).toEqual([])
    })

    it("says a passport's given names were compared without the middle name", () => {
        const [names] = compareWithVoter(passport, edited, ["firstName", "middleName"])
        expect(names.same).toBe(true)
        expect(middleNameNotChecked(passport, edited, names)).toBe("Santos")
        expect(firstNameOnlyText(names, edited, "Santos", t)).toBe(
            "The passport has no middle name, so it's compared on the first name alone: " +
                "ANA MARIA = Ana Maria (middle name Santos not checked)."
        )
        expect(t("approvalsScreen.review.sameWithoutMiddle")).toBe(
            "Same (middle name not on passport)"
        )
        // Names that are the same with the middle name need no explanation.
        const together = voter({first_name: "Ana", attributes: {middleName: ["Maria"]}})
        const [joint] = compareWithVoter(passport, together, ["firstName", "middleName"])
        expect(middleNameNotChecked(passport, together, joint)).toBe("")
        // Nor do other documents.
        const license = application({
            applicant_data: {
                "firstName": "ANA MARIA",
                "sequent.read-only.id-card-type": "driversLicense",
            },
        })
        const [licensed] = compareWithVoter(license, edited, ["firstName", "middleName"])
        expect(middleNameNotChecked(license, edited, licensed)).toBe("")
    })
})

describe("voterEdit", () => {
    // Decided at 20 seconds after the epoch.
    const DECIDED = new Date(20 * 1000).toISOString()
    const update = (id: number, seconds: number, voterId = "voter-1", username = "admin") => ({
        id,
        statement_timestamp: seconds,
        message: `Keycloak: UPDATE USER users/${voterId}`,
        username,
    })

    it("finds the latest edit of the voter by a named user after the decision", () => {
        const rows = [
            update(1, 25),
            update(2, 30),
            update(3, 40, "voter-2"),
            {...update(4, 50), message: "Keycloak: CREATE USER users/voter-1"},
        ]
        expect(voterEdit(rows, "voter-1", DECIDED)?.id).toBe(2)
        expect(voterEdit(rows, "voter-3", DECIDED)).toBeNull()
    })

    it("names no editor when nothing proves who changed the voter", () => {
        // Edited before the rules decided: not the change shown.
        expect(voterEdit([update(1, 10), update(2, 20)], "voter-1", DECIDED)).toBeNull()
        // No user on the event.
        expect(voterEdit([update(1, 30, "voter-1", "")], "voter-1", DECIDED)).toBeNull()
        // Another voter whose id starts the same, or a sub-resource of the voter.
        expect(voterEdit([update(1, 30, "voter-10")], "voter-1", DECIDED)).toBeNull()
        expect(
            voterEdit(
                [{...update(1, 30), message: "Keycloak: UPDATE USER users/voter-1/groups/g"}],
                "voter-1",
                DECIDED
            )
        ).toBeNull()
        // No time on the event, or no decision time.
        expect(
            voterEdit([{...update(1, 30), statement_timestamp: null}], "voter-1", DECIDED)
        ).toBeNull()
        expect(voterEdit([update(1, 30)], "voter-1", null)).toBeNull()
        expect(voterEdit([update(1, 30)], "", DECIDED)).toBeNull()
    })
})

// PQRI Annex A (Bid Bulletin No. 1, p. 87) scores the middle name on its own row. Synthetic values.
describe("middle name row", () => {
    it("folds middle names the way the rules do", () => {
        expect(sameMiddleName("Santos", "SANTOS")).toBe(true)
        expect(sameMiddleName("Santos", "Reyes")).toBe(false)
        expect(sameMiddleName("Ibañez", "IBANEZ")).toBe(true)
        expect(sameMiddleName("  de los  santos ", "DE LOS SANTOS")).toBe(true)
        for (const placeholder of ["", "N/A", "NA", "-", "_", " n/a "]) {
            expect(sameMiddleName("", placeholder)).toBe(true)
        }
        expect(sameMiddleName("", "Santos")).toBe(false)
        expect(foldMiddleName(" dela\tCruz ")).toBe("DELA CRUZ")
    })

    it("compares a passport middle name viz-ocr read on its own row, with its tier", () => {
        const read = application({
            applicant_data: {
                "firstName": "JUAN CARLOS",
                "middleName": "",
                "middleNameOcrPresent": "false",
                "middleNameOcrTier": "A",
                "sequent.read-only.id-card-type": "philippinePassport",
            },
        })
        expect(jointNames(applicantData(read))).toBe(false)
        expect(middleNameOcrTier(read)).toBe("A")
        const noMiddle = voter({first_name: "Juan Carlos", attributes: {middleName: ["N/A"]}})
        expect(compareWithVoter(read, noMiddle, ["firstName", "middleName"])).toEqual([
            {fields: ["firstName"], enrollment: "JUAN CARLOS", registry: "Juan Carlos", same: true},
            {fields: ["middleName"], enrollment: "", registry: "N/A", same: true},
        ])
        const withMiddle = voter({first_name: "Juan Carlos", attributes: {middleName: ["Santos"]}})
        expect(compareWithVoter(read, withMiddle, ["firstName", "middleName"])[1].same).toBe(false)
    })

    it("shows a Middle name row as not compared when the passport's wasn't read", () => {
        const passport = application()
        const registered = voter({first_name: "Juan Carlos", attributes: {middleName: ["Santos"]}})
        const [detail] = compareWithVoter(passport, registered, ["firstName", "middleName"])
        expect(middleNameNotRead(passport, registered, detail)).toBe("Santos")
        expect(middleNameOcrTier(passport)).toBe("")
        const typed = application({
            applicant_data: {
                "firstName": "Juan",
                "middleName": "Santos",
                "sequent.read-only.id-card-type": "philippinePassport",
            },
        })
        const [first] = compareWithVoter(typed, registered, ["firstName", "middleName"])
        expect(middleNameNotRead(typed, registered, first)).toBeNull()
    })
})

describe("Voter column name", () => {
    const enrollment = (middleName: string) =>
        application({
            applicant_data: {firstName: "JUAN", middleName, lastName: "DELA CRUZ"},
        })
    const registered = voter({attributes: {middleName: ["Santos"]}})

    it("shows the enrollment's own middle name", () => {
        expect(applicantNameWithMiddle(enrollment("REYES"), registered)).toEqual({
            name: "JUAN REYES DELA CRUZ",
            middleFromRegistry: false,
        })
    })

    it("falls back to the matched voter's middle name, marked as from the voter list", () => {
        for (const none of ["", "N/A"]) {
            expect(applicantNameWithMiddle(enrollment(none), registered)).toEqual({
                name: "JUAN Santos DELA CRUZ",
                middleFromRegistry: true,
            })
        }
        const noMiddle = voter({attributes: {middleName: ["-"]}})
        expect(applicantNameWithMiddle(enrollment(""), noMiddle).middleFromRegistry).toBe(false)
        expect(applicantNameWithMiddle(enrollment(""), undefined)).toEqual({
            name: "JUAN DELA CRUZ",
            middleFromRegistry: false,
        })
    })

    it("knows the matched voter only when the application is stored under one", () => {
        expect(matchedVoterId({applicant_id: "voter-1"})).toBe("voter-1")
        expect(matchedVoterId({applicant_id: "null"})).toBe("")
        expect(matchedVoterId({applicant_id: null})).toBe("")
    })
})
