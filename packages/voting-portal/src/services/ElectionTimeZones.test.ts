// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import i18next from "i18next"
import {
    EVotingPortalDateTimeFormat,
    IElectionEventPresentation,
    IElectionStatus,
    formatVotingPortalDateTime,
} from "@sequentech/ui-core"
import english from "../translations/en"
import core from "../../../ui-core/src/translations/en"
import {
    ASSOCIATION,
    IZonedConfiguration,
    OVERSEAS,
    TEST_VOTING_DUBAI,
    zonedElectionDates,
} from "../../../ui-essentials/src/components/SelectElection/__stories__/zonedFixtures"
import {
    ballotTimeZones,
    currentElectionDates,
    formatBallotTime,
    votingClosedMessage,
    withPlannedClose,
} from "./ElectionTimeZones"

const eventOf = (config: IZonedConfiguration) =>
    ({
        timezones: {configured: config.configured, primary: config.primary},
    }) as Pick<IElectionEventPresentation, "timezones">

const EVENT = {
    id: "event-closed",
    presentation: {voting_portal_datetime_format: EVotingPortalDateTimeFormat.ISO_LOCAL},
}
const format = (input: string, zone?: string) =>
    formatVotingPortalDateTime(input, EVENT as never, "en", zone)

const t = i18next.createInstance()
beforeAll(async () => {
    await t.init({
        lng: "en",
        resources: {
            en: {translation: {...english.translations, timezones: core.translations.timezones}},
        },
        interpolation: {escapeValue: false},
    })
})

// The dates as get_election_dates writes them: the Post's opening in its zone,
// the event-wide close in the primary.
const datesOf = (config: IZonedConfiguration, post: {opensAt: string; timeZone: string}) =>
    zonedElectionDates(post.opensAt, config.closesAt, {
        openZone: post.timeZone,
        closeZone: config.primary,
    })

const message = (
    config: IZonedConfiguration | null,
    ballots: Array<{timeZone: string; dates: ReturnType<typeof zonedElectionDates>}>,
    now: string
) =>
    votingClosedMessage({
        ballots: ballots.map(({timeZone, dates}) => ({
            electionDates: dates,
            zones: ballotTimeZones(config && eventOf(config), {timezone: timeZone}),
        })),
        now: new Date(now),
        t: t.t,
        lang: "en",
        formatDateTime: (input, zone) => format(input, zone),
    })

describe("ballotTimeZones", () => {
    it("is the Post's zone and the primary, by the sequent-core rule", () => {
        for (const config of [OVERSEAS, ASSOCIATION]) {
            for (const post of config.posts) {
                expect(ballotTimeZones(eventOf(config), {timezone: post.timeZone})).toEqual({
                    timeZone: post.timeZone,
                    closeTimeZone: config.primary,
                })
            }
            expect(ballotTimeZones(eventOf(config), {timezone: "Asia/Tokyo"})).toEqual({
                timeZone: config.primary,
                closeTimeZone: config.primary,
            })
        }
    })

    it("falls back to the ballot style's copies when the published records carry no zones", () => {
        expect(
            ballotTimeZones(
                {},
                {},
                {
                    election_event_presentation: eventOf(OVERSEAS),
                    election_presentation: {timezone: "Asia/Dubai"},
                }
            )
        ).toEqual({timeZone: "Asia/Dubai", closeTimeZone: "Asia/Manila"})
    })

    it("is nothing for an event without timezones, so its dates render as before", () => {
        expect(ballotTimeZones(undefined, undefined)).toBeUndefined()
        expect(ballotTimeZones({}, {timezone: "Asia/Dubai"}, {})).toBeUndefined()
        expect(
            ballotTimeZones({timezones: {configured: [], primary: " "}}, {timezone: "Asia/Dubai"})
        ).toBeUndefined()
    })
})

describe("formatBallotTime (Ballot Locator)", () => {
    const instant = new Date(OVERSEAS.closesAt)

    it("names the Post's zone", () => {
        expect(
            formatBallotTime(instant, {
                event: EVENT as never,
                zones: ballotTimeZones(eventOf(OVERSEAS), {timezone: "Asia/Dubai"}),
                t: t.t,
                lang: "en",
            })
        ).toBe("2028-05-08 15:00 Gulf Standard Time")
    })

    it("renders as before for an event without timezones", () => {
        expect(
            formatBallotTime(instant, {
                event: EVENT as never,
                zones: ballotTimeZones({}, {timezone: "Asia/Dubai"}),
                t: t.t,
                lang: "en",
            })
        ).toBe(format(OVERSEAS.closesAt))
    })
})

describe("votingClosedMessage", () => {
    const [DUBAI, NAIROBI] = OVERSEAS.posts
    const [CENTRAL, CANARY] = ASSOCIATION.posts

    it("gives the close in the primary with the Post's time (the closed draft)", () => {
        expect(
            message(
                OVERSEAS,
                [
                    {timeZone: DUBAI.timeZone, dates: datesOf(OVERSEAS, DUBAI)},
                    {timeZone: DUBAI.timeZone, dates: TEST_VOTING_DUBAI},
                ],
                OVERSEAS.now.closed
            )
        ).toBe(
            "Voting closed on 2028-05-08 19:00 Philippine Standard Time (2028-05-08 15:00 Gulf Standard Time)."
        )
        expect(
            message(
                OVERSEAS,
                [{timeZone: NAIROBI.timeZone, dates: datesOf(OVERSEAS, NAIROBI)}],
                OVERSEAS.now.closed
            )
        ).toBe(
            "Voting closed on 2028-05-08 19:00 Philippine Standard Time (2028-05-08 14:00 East Africa Time)."
        )
    })

    it("names the close once when the Post's clock reads the same as the primary's", () => {
        expect(
            message(
                ASSOCIATION,
                [{timeZone: CENTRAL.timeZone, dates: datesOf(ASSOCIATION, CENTRAL)}],
                ASSOCIATION.now.closed
            )
        ).toBe("Voting closed on 2028-06-09 20:00 Central European Summer Time.")
        expect(
            message(
                ASSOCIATION,
                [{timeZone: CANARY.timeZone, dates: datesOf(ASSOCIATION, CANARY)}],
                ASSOCIATION.now.closed
            )
        ).toBe(
            "Voting closed on 2028-06-09 20:00 Central European Summer Time (2028-06-09 19:00 Western European Summer Time)."
        )
    })

    it("a Post's own close, the latest one, shows once in the Post's zone", () => {
        expect(
            message(
                OVERSEAS,
                [{timeZone: DUBAI.timeZone, dates: TEST_VOTING_DUBAI}],
                "2028-04-08T20:30:00.000Z"
            )
        ).toBe("Voting closed on 2028-04-08 23:59 Gulf Standard Time.")
    })

    it("says nothing while a listed ballot's close is still ahead", () => {
        // The test voting closed on 08 Apr; the election opens on 09 Apr.
        expect(
            message(
                OVERSEAS,
                [
                    {timeZone: DUBAI.timeZone, dates: datesOf(OVERSEAS, DUBAI)},
                    {timeZone: DUBAI.timeZone, dates: TEST_VOTING_DUBAI},
                ],
                "2028-04-08T19:59:30.000Z"
            )
        ).toBeUndefined()
        expect(
            message(
                ASSOCIATION,
                ASSOCIATION.posts.map((post) => ({
                    timeZone: post.timeZone,
                    dates: datesOf(ASSOCIATION, post),
                })),
                ASSOCIATION.now.open
            )
        ).toBeUndefined()
    })

    it.each([
        undefined,
        {scheduled_at: null},
        {scheduled_at: OVERSEAS.closesAt, timezone: OVERSEAS.primary},
    ])("shows a recorded manual close with scheduled authority %j", (authoritative_close) => {
        expect(
            message(
                OVERSEAS,
                [
                    {
                        timeZone: DUBAI.timeZone,
                        dates: {
                            ...datesOf(OVERSEAS, DUBAI),
                            last_started_at: "2028-04-09T00:00:00Z",
                            last_stopped_at: "2028-04-09T02:00:00Z",
                            authoritative_close,
                        },
                    },
                ],
                "2028-04-09T03:00:00Z"
            )
        ).toBe(
            "Voting closed on 2028-04-09 10:00 Philippine Standard Time (2028-04-09 06:00 Gulf Standard Time)."
        )
    })

    it("shows an unscheduled manual close but suppresses a previous cycle's stop", () => {
        const dates = {last_stopped_at: "2028-04-09T02:00:00Z"}
        expect(message(OVERSEAS, [{timeZone: DUBAI.timeZone, dates}], "2028-04-09T03:00:00Z")).toBe(
            "Voting closed on 2028-04-09 10:00 Philippine Standard Time (2028-04-09 06:00 Gulf Standard Time)."
        )
        expect(
            message(
                OVERSEAS,
                [
                    {
                        timeZone: DUBAI.timeZone,
                        dates: {...dates, last_started_at: "2028-04-09T02:30:00Z"},
                    },
                ],
                "2028-04-09T03:00:00Z"
            )
        ).toBeUndefined()
    })

    it("does not reuse a manual close from before a later opening", () => {
        expect(
            message(
                OVERSEAS,
                [
                    {
                        timeZone: DUBAI.timeZone,
                        dates: {
                            ...datesOf(OVERSEAS, DUBAI),
                            last_started_at: "2028-04-10T00:00:00Z",
                            last_stopped_at: "2028-04-09T02:00:00Z",
                        },
                    },
                ],
                "2028-04-10T01:00:00Z"
            )
        ).toBeUndefined()
    })

    it("says nothing without a close date, or for an event without timezones", () => {
        expect(
            message(OVERSEAS, [{timeZone: "Asia/Dubai", dates: {}}], OVERSEAS.now.closed)
        ).toBeUndefined()
        expect(
            message(
                null,
                [{timeZone: DUBAI.timeZone, dates: datesOf(OVERSEAS, DUBAI)}],
                OVERSEAS.now.closed
            )
        ).toBeUndefined()
    })
})

describe("live voting dates", () => {
    it("overlays the chosen channel while retaining scheduled authority and the immutable publication", () => {
        const published = {
            last_stopped_at: "2027-01-01T00:00:00Z",
            authoritative_close: {scheduled_at: "2030-01-01T00:00:00Z"},
        }
        const original = JSON.stringify(published)
        const status = {
            voting_period_dates: {
                last_started_at: "2028-04-09T00:00:00Z",
                last_stopped_at: "2028-04-09T02:00:00Z",
            },
            kiosk_voting_period_dates: {last_stopped_at: "2028-04-09T02:30:00Z"},
        } as IElectionStatus
        expect(currentElectionDates(published, status, false)).toMatchObject({
            last_stopped_at: "2028-04-09T02:00:00Z",
            authoritative_close: {scheduled_at: "2030-01-01T00:00:00Z"},
        })
        expect(currentElectionDates(published, status, true)?.last_stopped_at).toBe(
            "2028-04-09T02:30:00Z"
        )
        expect(JSON.stringify(published)).toBe(original)
        expect(currentElectionDates(published, undefined, false)).toBe(published)
    })
})

describe("withPlannedClose (meta#15607)", () => {
    const planned = {scheduled_at: "2026-12-11T19:00:00+08:00", timezone: "Asia/Manila"}

    it("carries the election's planned close into the dates", () => {
        expect(withPlannedClose({first_started_at: "x"}, {planned_voting_close: planned})).toEqual({
            first_started_at: "x",
            planned_close: planned,
        })
    })

    it("leaves the dates alone without one", () => {
        const dates = {first_started_at: "x"}
        expect(withPlannedClose(dates, {})).toBe(dates)
        expect(withPlannedClose(dates, null)).toBe(dates)
    })
})
