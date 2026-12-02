/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import "@testing-library/jest-dom"
import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {PackageScheduleImport} from "./PackageScheduleImport"
import {PackageScheduleMode, PackageScheduleRequest, PluginHost} from "../contracts"
import {ScheduleChange, ScheduleCounts, SchedulePreview, Task} from "./model"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
    }),
}))

const TZ = "Asia/Manila"
const SHA = (digit: string) => digit.repeat(64)
const task = (title: string, day: number): Task =>
    ({
        title,
        type: "task",
        start: `2028-04-${day}T08:00:00+08:00`,
        end: `2028-04-${day + 1}T08:00:00+08:00`,
        status: "not_started",
        notes: "",
        order: 0,
    }) as Task

const counts = (partial: Partial<ScheduleCounts>): ScheduleCounts => ({
    create: 0,
    update: 0,
    unchanged: 0,
    delete: 0,
    kept: 0,
    ...partial,
})

/**
 * The verified-package API as the Portal sees it. The schedule and its source
 * live only on the "server" side: requests carry the uploaded document only.
 */
class FakePackageServer {
    uploads: File[] = []
    requests: Array<[PackageScheduleMode, PackageScheduleRequest]> = []
    previews: SchedulePreview[] = []
    execute = jest.fn()

    uploadDocument = jest.fn(async (file: File) => {
        this.uploads.push(file)
        return `doc-${this.uploads.length}`
    })

    packageSchedule = jest.fn(
        async (mode: PackageScheduleMode, request: PackageScheduleRequest): Promise<unknown> => {
            this.requests.push([mode, request])
            if (mode === PackageScheduleMode.Preview) {
                const next = this.previews.shift()
                if (!next) throw new Error("no preview queued")
                return next
            }
            return {project: {id: "project-1"}, import: {}}
        }
    )

    host(roles: string[] = ["projects-manage"]): PluginHost {
        return {
            execute: this.execute,
            can: (permission) => roles.includes(permission),
            uploadDocument: this.uploadDocument,
            packageSchedule: this.packageSchedule as unknown as PluginHost["packageSchedule"],
        }
    }
}

const preview = (partial: Partial<SchedulePreview>): SchedulePreview => ({
    project_id: "project-1",
    project_exists: false,
    name: "Overseas voting 2028",
    timezone: TZ,
    source: {key: "CFG-PH-2028", revision: 1, sha256: SHA("a")},
    previous_source: null,
    valid: true,
    errors: [],
    skipped: [],
    tasks: [],
    counts: counts({}),
    ...partial,
})

const setup = (server: FakePackageServer) => {
    const onImported = jest.fn()
    const onClose = jest.fn()
    render(<PackageScheduleImport host={server.host()} onClose={onClose} onImported={onImported} />)
    return {onImported, onClose}
}

const choose = (name = "delivery.zip") =>
    fireEvent.change(screen.getByLabelText("projects.package.choose"), {
        target: {files: [new File(["PK"], name, {type: "application/zip"})]},
    })
/** The upload finished and the package can be previewed. */
const uploaded = async (server: FakePackageServer) => {
    await waitFor(() => expect(button("projects.package.preview")).toBeEnabled())
    expect(server.uploadDocument).toHaveBeenCalledTimes(1)
}
const nameField = () => screen.getByLabelText(/projects.create.name/)
const button = (name: string) => screen.getByRole("button", {name})

test("the dialog's content, which scrolls with a long preview, is reachable by keyboard", () => {
    setup(new FakePackageServer())
    const content = screen.getByRole("region", {name: "projects.package.title"})
    expect(content).toHaveAttribute("tabindex", "0")
    expect(screen.getByRole("dialog", {name: "projects.package.title"})).toContainElement(content)
})

test("a package is previewed, then imported, sending only the document, name and timezone", async () => {
    const server = new FakePackageServer()
    server.previews.push(
        preview({
            tasks: [
                {
                    id: "t1",
                    key: "voting-period/e1",
                    change: ScheduleChange.Create,
                    task: task("Voting — Madrid", 10),
                },
            ],
            counts: counts({create: 1}),
        })
    )
    const {onImported} = setup(server)
    fireEvent.change(nameField(), {target: {value: "Overseas voting 2028"}})
    choose()
    await uploaded(server)
    expect(button("projects.package.commit")).toBeDisabled()

    fireEvent.click(button("projects.package.preview"))
    const status = await screen.findByRole("status")
    expect(status).toHaveTextContent(/projects.package.create/)
    expect(status).toHaveTextContent(/"revision":1/)
    expect(status).toHaveTextContent(/"create":1/)
    expect(
        within(screen.getByRole("table", {name: "projects.package.table"})).getByText(
            "projects.package.changes.create"
        )
    ).toBeInTheDocument()

    fireEvent.click(button("projects.package.commit"))
    await waitFor(() => expect(onImported).toHaveBeenCalledWith("project-1"))
    expect(server.requests).toEqual([
        [
            PackageScheduleMode.Preview,
            {
                document_id: "doc-1",
                applied_task_id: null,
                name: "Overseas voting 2028",
                timezone: null,
            },
        ],
        [
            PackageScheduleMode.Import,
            {
                document_id: "doc-1",
                applied_task_id: null,
                name: "Overseas voting 2028",
                timezone: null,
            },
        ],
    ])
    // The client gateway is never used to write a plan.
    expect(server.execute).not.toHaveBeenCalled()
})

test("importing the same package again shows that nothing changes and kept tasks stay", async () => {
    const server = new FakePackageServer()
    server.previews.push(
        preview({
            project_exists: true,
            previous_source: {key: "CFG-PH-2028", revision: 1, sha256: SHA("a")},
            tasks: [
                {
                    id: "t1",
                    key: "voting-period/e1",
                    change: ScheduleChange.Unchanged,
                    task: task("Voting — Madrid", 10),
                },
            ],
            counts: counts({unchanged: 1, kept: 2}),
        })
    )
    const {onImported} = setup(server)
    fireEvent.change(nameField(), {target: {value: "Any name"}})
    choose()
    await uploaded(server)
    fireEvent.click(button("projects.package.preview"))
    const status = await screen.findByRole("status")
    expect(status).toHaveTextContent(/projects.package.update/)
    expect(status).toHaveTextContent("projects.package.noChanges")
    expect(status).toHaveTextContent(/projects.package.kept \{"count":2\}/)
    // Repeating an import is allowed: it is idempotent on the server.
    expect(button("projects.package.commit")).toBeEnabled()
    fireEvent.click(button("projects.package.commit"))
    await waitFor(() => expect(onImported).toHaveBeenCalledWith("project-1"))
})

test("a later revision lists updates and removals and keeps tasks people added", async () => {
    const server = new FakePackageServer()
    server.previews.push(
        preview({
            project_exists: true,
            source: {key: "CFG-PH-2028", revision: 2, sha256: SHA("b")},
            previous_source: {key: "CFG-PH-2028", revision: 1, sha256: SHA("a")},
            tasks: [
                {
                    id: "t1",
                    key: "voting-period/e1",
                    change: ScheduleChange.Update,
                    task: {...task("Voting — Madrid", 11), status: "in_progress"} as Task,
                },
                {
                    id: "t2",
                    key: "allow-tally/e1",
                    change: ScheduleChange.Delete,
                    task: task("Tally allowed — Madrid", 20),
                },
            ],
            counts: counts({update: 1, delete: 1, kept: 1}),
        })
    )
    setup(server)
    fireEvent.change(nameField(), {target: {value: "Plan"}})
    choose()
    await uploaded(server)
    fireEvent.click(button("projects.package.preview"))
    const status = await screen.findByRole("status")
    expect(status).toHaveTextContent(/"from":1/)
    expect(status).toHaveTextContent(/"revision":2/)
    expect(status).toHaveTextContent(/"update":1/)
    expect(status).toHaveTextContent(/"delete":1/)
    expect(status).toHaveTextContent(/projects.package.kept \{"count":1\}/)
    const table = screen.getByRole("table", {name: "projects.package.table"})
    expect(within(table).getByText("projects.package.changes.update")).toBeInTheDocument()
    expect(within(table).getByText("projects.package.changes.delete")).toBeInTheDocument()
})

test("changing a value after the preview requires a new preview", async () => {
    const server = new FakePackageServer()
    server.previews.push(
        preview({counts: counts({create: 1})}),
        preview({counts: counts({create: 1})})
    )
    setup(server)
    fireEvent.change(nameField(), {target: {value: "Plan"}})
    choose()
    await uploaded(server)
    fireEvent.click(button("projects.package.preview"))
    await screen.findByRole("status")
    expect(button("projects.package.commit")).toBeEnabled()

    fireEvent.change(nameField(), {target: {value: "Another plan"}})
    expect(screen.getByText("projects.package.stale")).toBeInTheDocument()
    expect(button("projects.package.commit")).toBeDisabled()
    fireEvent.click(button("projects.package.preview"))
    await waitFor(() => expect(button("projects.package.commit")).toBeEnabled())
    expect(server.requests[1][1].name).toBe("Another plan")
})

test("an invalid schedule shows its problems and cannot be imported", async () => {
    const server = new FakePackageServer()
    server.previews.push(
        preview({
            valid: false,
            errors: [
                {line: 4, message: "DO_SOMETHING is not a known scheduled event"},
                {line: 0, message: "Revision 1 is older than revision 3"},
            ],
        })
    )
    setup(server)
    fireEvent.change(nameField(), {target: {value: "Plan"}})
    choose()
    await uploaded(server)
    fireEvent.click(button("projects.package.preview"))
    const status = await screen.findByRole("status")
    expect(status).toHaveTextContent(/"line":4/)
    expect(status).toHaveTextContent("Revision 1 is older than revision 3")
    expect(button("projects.package.commit")).toBeDisabled()
})

test("an encrypted package is refused without uploading it", async () => {
    const server = new FakePackageServer()
    setup(server)
    choose("delivery.ezip")
    expect(await screen.findByText("projects.package.encrypted")).toBeInTheDocument()
    expect(server.uploadDocument).not.toHaveBeenCalled()
    expect(button("projects.package.preview")).toBeDisabled()
})

test("a refusal from the server is shown and nothing is imported", async () => {
    const server = new FakePackageServer()
    server.packageSchedule.mockRejectedValueOnce(
        new Error("A plan's schedule must come from a signed configuration package")
    )
    const {onImported} = setup(server)
    fireEvent.change(nameField(), {target: {value: "Plan"}})
    choose()
    await uploaded(server)
    fireEvent.click(button("projects.package.preview"))
    expect(
        await screen.findByText("A plan's schedule must come from a signed configuration package")
    ).toBeInTheDocument()
    expect(button("projects.package.commit")).toBeDisabled()
    expect(onImported).not.toHaveBeenCalled()
})

test("a failed upload can be retried with the same file", async () => {
    const server = new FakePackageServer()
    server.uploadDocument.mockRejectedValueOnce(new Error("projects.package.uploadFailed"))
    setup(server)
    fireEvent.change(nameField(), {target: {value: "Plan"}})
    const file = new File(["PK"], "delivery.zip", {type: "application/zip"})
    const input = screen.getByLabelText("projects.package.choose") as HTMLInputElement
    fireEvent.change(input, {target: {files: [file]}})
    expect(await screen.findByText("projects.package.uploadFailed")).toBeInTheDocument()
    // The input was cleared, so the same file is a new choice.
    expect(input.value).toBe("")
    fireEvent.change(input, {target: {files: [file]}})
    await waitFor(() => expect(button("projects.package.preview")).toBeEnabled())
    expect(server.uploadDocument).toHaveBeenCalledTimes(2)
})

describe("the package applied in Settings", () => {
    const applied = {
        task_id: "apply-task-1",
        sha256: SHA("b"),
        applied_at: "2028-01-02T03:04:00Z",
    }
    const setupApplied = (server: FakePackageServer, found: typeof applied | null) => {
        const appliedPackage = jest.fn(async () => found)
        const host: PluginHost = {...server.host(), appliedPackage}
        render(<PackageScheduleImport host={host} onClose={jest.fn()} onImported={jest.fn()} />)
        return appliedPackage
    }

    test("is planned by its receipt: nothing is uploaded and no document is sent", async () => {
        const server = new FakePackageServer()
        server.previews.push(preview({counts: counts({create: 1})}))
        const appliedPackage = setupApplied(server, applied)
        fireEvent.change(nameField(), {target: {value: "Overseas voting 2028"}})
        fireEvent.click(button("projects.package.useApplied"))
        await waitFor(() => expect(button("projects.package.preview")).toBeEnabled())
        expect(appliedPackage).toHaveBeenCalledTimes(1)
        const label = screen.getByText(/projects.package.applied/)
        expect(label).toHaveTextContent(SHA("b").slice(0, 12))

        fireEvent.click(button("projects.package.preview"))
        await screen.findByRole("status")
        expect(server.requests).toEqual([
            [
                PackageScheduleMode.Preview,
                {
                    document_id: null,
                    applied_task_id: "apply-task-1",
                    name: "Overseas voting 2028",
                    timezone: null,
                },
            ],
        ])
        expect(server.uploadDocument).not.toHaveBeenCalled()
    })

    test("says to apply a package in Settings first when none was", async () => {
        const server = new FakePackageServer()
        setupApplied(server, null)
        fireEvent.change(nameField(), {target: {value: "Overseas voting 2028"}})
        fireEvent.click(button("projects.package.useApplied"))
        expect(await screen.findByText("projects.package.noneApplied")).toBeInTheDocument()
        expect(button("projects.package.preview")).toBeDisabled()
        expect(server.requests).toEqual([])
    })

    test("is offered only when the host can find it", () => {
        setup(new FakePackageServer())
        expect(screen.queryByRole("button", {name: "projects.package.useApplied"})).toBeNull()
    })
})
