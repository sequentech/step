// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Page} from "@playwright/test"
import {test, expect, type AdminPortal} from "../fixtures"
import {EVENT_ID, EVENT_ROLES, TENANT_ID, electionEvent, listOf, mockEvent, openEvent} from "./data"
import {mockTask, taskExecution} from "../settings/data"

const sidebarRoles = [
    ...EVENT_ROLES,
    "election-event-create",
    "election-event-delete",
    "election-event-archive",
]

async function sidebarAction(page: Page, name: string) {
    await page.getByRole("link", {name: "Council election", exact: true}).hover()
    // The sidebar's More icon has no accessible button or name.
    await page.locator(".menu-actions-sequent_backend_election_event #MoreHorizIcon").click()
    await page.getByRole("menuitem", {name, exact: true}).click()
    return page.getByRole("dialog", {name: "Warning", exact: true})
}

test.describe("event sidebar actions", () => {
    test.use({roles: sidebarRoles})

    test("cancels deletion, then deletes precisely the selected event and reloads the tree", async ({
        page,
        portal,
    }) => {
        mockEvent(portal)
        let deleted = false
        portal.settings.QUERY_FAST_POLL_INTERVAL_MS = 100
        portal.graphql.on("election_events_tree", () => ({
            data: {sequent_backend_election_event: deleted ? [] : [electionEvent()]},
        }))
        const task = () =>
            taskExecution("DELETE_ELECTION_EVENT", {
                execution_status: deleted ? "SUCCESS" : "IN_PROGRESS",
            })
        mockTask(portal, task)
        portal.graphql.on("DeleteElectionEvent", () => ({
            data: {delete_election_event: {id: EVENT_ID, error_msg: null, task_execution: task()}},
        }))
        await openEvent(page, portal)
        const canceled = await sidebarAction(page, "Remove this Election Event")
        await canceled.getByRole("button", {name: "Cancel", exact: true}).click()
        expect(portal.graphql.callsTo("DeleteElectionEvent")).toHaveLength(0)
        const confirmed = await sidebarAction(page, "Remove this Election Event")
        await confirmed.getByRole("button", {name: "Delete", exact: true}).click()
        await expect.poll(() => portal.graphql.callsTo("GetTaskById").length).toBeGreaterThan(0)
        const calls = portal.graphql.callsTo("DeleteElectionEvent")
        expect(calls).toHaveLength(1)
        expect(calls[0].variables).toEqual({electionEventId: EVENT_ID})
        expect(calls[0].headers["x-hasura-role"]).toBe("election-event-delete")
        expect(portal.graphql.callsTo("GetTaskById")[0].variables).toEqual({task_id: task().id})
        deleted = true
        await page.clock.runFor(250)
        await expect(page.getByText("SUCCESS", {exact: true})).toBeVisible()
        await expect(page.getByRole("link", {name: "Council election", exact: true})).toHaveCount(0)
    })

    for (const archived of [false, true]) {
        test(`${archived ? "unarchives" : "archives"} the selected event only after confirmation`, async ({
            page,
            portal,
        }) => {
            let current = electionEvent({is_archived: archived})
            mockEvent(portal, () => current)
            portal.graphql.on("election_events_tree", ({variables}) => ({
                data: {
                    sequent_backend_election_event:
                        variables.isArchived === current.is_archived ? [current] : [],
                },
            }))
            portal.graphql.on("update_sequent_backend_election_event", ({variables}) => {
                current = {...current, ...(variables._set as object)}
                return {
                    data: {
                        update_sequent_backend_election_event: {
                            affected_rows: 1,
                            returning: [current],
                        },
                    },
                }
            })
            await openEvent(page, portal)
            if (archived) await page.getByText("Archived", {exact: true}).click()
            const action = archived ? "Unarchive" : "Archive"
            const canceled = await sidebarAction(page, `${action} this Election Event`)
            await canceled.getByRole("button", {name: "Cancel", exact: true}).click()
            expect(portal.graphql.callsTo("update_sequent_backend_election_event")).toHaveLength(0)
            const confirmed = await sidebarAction(page, `${action} this Election Event`)
            await confirmed.getByRole("button", {name: action, exact: true}).click()
            await expect(
                page.getByText(`The item has been ${archived ? "unarchived" : "archived"}`, {
                    exact: true,
                })
            ).toBeVisible()
            const calls = portal.graphql.callsTo("update_sequent_backend_election_event")
            expect(calls).toHaveLength(1)
            expect(calls[0].variables).toEqual({
                where: {id: {_eq: EVENT_ID}},
                _set: {is_archived: !archived},
            })
            expect(calls[0].headers["x-hasura-role"]).toBe("election-event-write")
        })
    }
})

const logRoles = [...EVENT_ROLES, "election-event-logs-tab", "logs-read", "logs-export"]
const LOG_TABLE_VIEWPORT = {width: 1920, height: 1080}
function mockLogs(portal: AdminPortal) {
    mockEvent(portal)
    // The export dialog lists the event's areas for its scope and report filters.
    portal.graphql.on("sequent_backend_area", listOf("sequent_backend_area", []))
    portal.graphql.on("listElectoralLog", () => ({
        data: {
            listElectoralLog: {
                items: [
                    {
                        id: 1,
                        created: 1768478400,
                        statement_timestamp: 1768478400,
                        statement_kind: "info",
                        user_id: "synthetic-admin",
                        message: JSON.stringify({
                            username: "synthetic-admin",
                            statement: {
                                head: {
                                    event_type: "Election created",
                                    log_type: "info",
                                    description: "Synthetic event created",
                                },
                            },
                        }),
                    },
                ],
                total: {aggregate: {count: 1}},
            },
        },
    }))
}

test.describe("event activity log exports", () => {
    // Wide enough for the table: a list under 1,000 px shows two lines per entry.
    test.use({roles: logRoles, viewport: LOG_TABLE_VIEWPORT})
    for (const format of ["CSV", "SQL", "PDF"]) {
        test(`confirms the exact ${format} export and tracks its task`, async ({page, portal}) => {
            mockLogs(portal)
            let done = false
            portal.settings.QUERY_FAST_POLL_INTERVAL_MS = 100
            const task = () =>
                taskExecution("EXPORT_ACTIVITY_LOGS_REPORT", {
                    execution_status: done ? "SUCCESS" : "IN_PROGRESS",
                })
            mockTask(portal, task)
            portal.graphql.on("ExportElectionEventLogs", () => ({
                data: {
                    export_election_event_logs: {
                        document_id: "logs-document",
                        task_execution: task(),
                    },
                },
            }))
            await openEvent(page, portal, "Logs")
            await expect(
                page.getByRole("cell", {name: "synthetic-admin", exact: true}).first()
            ).toBeVisible()
            for (const confirm of [false, true]) {
                await page.getByRole("button", {name: "Export", exact: true}).click()
                await page
                    .getByRole("dialog")
                    .getByRole("radio", {name: format, exact: true})
                    .check()
                expect(portal.graphql.callsTo("ExportElectionEventLogs")).toHaveLength(0)
                await page
                    .getByRole("dialog")
                    .getByRole("button", {name: confirm ? "Export" : "Cancel", exact: true})
                    .click()
                await expect(page.getByRole("dialog")).toHaveCount(0)
            }
            await expect.poll(() => portal.graphql.callsTo("GetTaskById").length).toBeGreaterThan(0)
            const calls = portal.graphql.callsTo("ExportElectionEventLogs")
            expect(calls).toHaveLength(1)
            expect(calls[0].variables).toEqual({
                electionEventId: EVENT_ID,
                format,
                scope: "ALL",
                electionId: null,
                areaId: null,
                username: null,
                // The whole log as CSV or PDF is the activity logs report, with its
                // filters (none chosen); SQL takes none.
                areaIds: null,
                accountKind: null,
                tallyAuthorization: format === "SQL" ? null : false,
                createdFrom: null,
                createdTo: null,
                timeZone: "UTC",
            })
            expect(calls[0].headers["x-hasura-role"]).toBe("logs-export")
            expect(
                portal.oidc.verifyAccessToken(
                    calls[0].headers.authorization.replace(/^Bearer /, "")
                )
            ).toMatchObject({"https://hasura.io/jwt/claims": {"x-hasura-tenant-id": TENANT_ID}})
            done = true
            await page.clock.runFor(250)
            await expect(page.getByText("SUCCESS", {exact: true})).toBeVisible()
        })
    }

    test("exports one account of the event", async ({page, portal}) => {
        mockLogs(portal)
        mockTask(portal, () => taskExecution("EXPORT_ACTIVITY_LOGS_REPORT"))
        portal.graphql.on("ExportElectionEventLogs", () => ({
            data: {
                export_election_event_logs: {
                    document_id: "logs-document",
                    task_execution: taskExecution("EXPORT_ACTIVITY_LOGS_REPORT"),
                },
            },
        }))
        await openEvent(page, portal, "Logs")
        await expect(
            page.getByRole("cell", {name: "synthetic-admin", exact: true}).first()
        ).toBeVisible()
        await page.getByRole("button", {name: "Export", exact: true}).click()
        const dialog = page.getByRole("dialog", {name: "Export logs", exact: true})
        await dialog.getByRole("combobox", {name: "Scope"}).click()
        await expect(page.getByRole("option")).toHaveText([
            "The whole election event",
            "One election",
            "One area",
            "One account",
        ])
        await page.getByRole("option", {name: "One account", exact: true}).click()
        await expect(dialog.getByRole("button", {name: "Export", exact: true})).toBeDisabled()
        await dialog.getByRole("textbox", {name: "Username"}).fill("synthetic-admin")
        // Only the tenant log adds an account's entries from every election event.
        await expect(dialog.getByRole("checkbox")).toHaveCount(0)
        await dialog.getByRole("button", {name: "Export", exact: true}).click()
        await expect.poll(() => portal.graphql.callsTo("ExportElectionEventLogs").length).toBe(1)
        expect(portal.graphql.callsTo("ExportElectionEventLogs")[0].variables).toEqual({
            electionEventId: EVENT_ID,
            format: "CSV",
            scope: "ACCOUNT",
            electionId: null,
            areaId: null,
            username: "synthetic-admin",
            areaIds: null,
            accountKind: null,
            tallyAuthorization: null,
            createdFrom: null,
            createdTo: null,
            timeZone: "UTC",
        })
        expect(portal.graphql.callsTo("ExportTenantLogs")).toEqual([])
    })
})

test.describe("event log entries", () => {
    test.use({roles: logRoles})

    test("opens an entry's details on a click, and closes them with Escape", async ({
        page,
        portal,
    }) => {
        mockLogs(portal)
        await openEvent(page, portal, "Logs")
        await expect(
            page.getByText(
                "Everything done in this election event. Sign-ins and changes outside it are in Settings > Logs.",
                {exact: true}
            )
        ).toBeVisible()
        await page.getByText("Synthetic event created", {exact: true}).click()
        const dialog = page.getByRole("dialog", {name: "Log entry 1", exact: true})
        await expect(dialog.getByText("Synthetic event created", {exact: true})).toBeVisible()
        await expect(dialog.getByText("synthetic-admin", {exact: true})).toBeVisible()
        await expect(dialog.getByText("Election event log", {exact: true})).toBeVisible()
        await expect(dialog.getByText(EVENT_ID, {exact: true})).toBeVisible()
        await expect(dialog.getByRole("button")).toHaveText(["Close"])
        await page.keyboard.press("Escape")
        await expect(page.getByRole("dialog")).toHaveCount(0)
        // The event's log is read with its event, as the default role.
        const calls = portal.graphql.callsTo("listElectoralLog")
        expect(calls[0].variables).toMatchObject({election_event_id: EVENT_ID})
        expect(calls[0].headers["x-hasura-role"]).not.toBe("tenant-logs-read")
        expect(portal.graphql.callsTo("listTenantLog")).toEqual([])
    })
})

test.describe("action permissions", () => {
    test.use({
        roles: logRoles.filter((role) => role !== "logs-export"),
        viewport: LOG_TABLE_VIEWPORT,
    })
    test("shows log rows but no export or destructive sidebar action without those permissions", async ({
        page,
        portal,
    }) => {
        mockLogs(portal)
        await openEvent(page, portal, "Logs")
        await expect(
            page.getByRole("cell", {name: "synthetic-admin", exact: true}).first()
        ).toBeVisible()
        await expect(page.getByRole("button", {name: "Export", exact: true})).toHaveCount(0)
        await expect(
            page.locator(".menu-actions-sequent_backend_election_event #MoreHorizIcon")
        ).toHaveCount(0)
        expect(portal.graphql.calls.some((call) => call.query.trim().startsWith("mutation"))).toBe(
            false
        )
    })
})
