// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {decomposeColor, getContrastRatio} from "@mui/material"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {PackageScheduleImport} from "./PackageScheduleImport"
import {PackageScheduleMode, PackageScheduleRequest, PluginHost} from "../contracts"
import {Permission, ScheduleChange, SchedulePreview, Task} from "./model"

const task = (title: string, start: string, end: string | null): Task =>
    ({
        title,
        type: end ? "task" : "milestone",
        start,
        end,
        status: "not_started",
        notes: "",
        order: 0,
    }) as Task

/** Revision 2 of a package already planned from revision 1. */
const update: SchedulePreview = {
    project_id: "00000000-0000-4000-8000-000000000001",
    project_exists: true,
    name: "Overseas voting 2028",
    timezone: "Asia/Manila",
    source: {key: "CFG-PH-2028", revision: 2, sha256: "b".repeat(64)},
    previous_source: {key: "CFG-PH-2028", revision: 1, sha256: "a".repeat(64)},
    valid: true,
    errors: [],
    skipped: [],
    tasks: [
        {
            id: "t1",
            key: "readiness-test/e1",
            change: ScheduleChange.Unchanged,
            task: task(
                "Election Readiness Test — Madrid",
                "2028-03-01T09:00:00+08:00",
                "2028-03-01T17:00:00+08:00"
            ),
        },
        {
            id: "t2",
            key: "voting-period/e1",
            change: ScheduleChange.Update,
            task: task("Voting — Madrid", "2028-04-10T08:00:00+08:00", "2028-05-10T18:00:00+08:00"),
        },
        {
            id: "t3",
            key: "allow-tally/e1",
            change: ScheduleChange.Delete,
            task: task("Tally allowed — Madrid", "2028-05-09T19:00:00+08:00", null),
        },
    ],
    counts: {create: 0, update: 1, unchanged: 1, delete: 1, kept: 1},
}

let requests: Array<[PackageScheduleMode, PackageScheduleRequest]> = []

/** The verified-package routes: the schedule never travels from the browser. */
const host = (preview: SchedulePreview): PluginHost => ({
    execute: async () => {
        throw new Error("Package schedules are not imported through the plugin gateway")
    },
    can: (permission) => permission === Permission.Manage || permission === "document-upload",
    uploadDocument: async () => "00000000-0000-4000-8000-0000000000d1",
    packageSchedule: async <T,>(mode: PackageScheduleMode, request: PackageScheduleRequest) => {
        requests.push([mode, request])
        return (mode === PackageScheduleMode.Preview
            ? preview
            : {project: {id: preview.project_id}, import: {}}) as unknown as T
    },
})

const meta = {
    title: "Admin/Plugins/PackageScheduleImport",
    component: PackageScheduleImport,
    args: {host: host(update), onClose: fn(), onImported: fn()},
    beforeEach: () => {
        requests = []
    },
} satisfies Meta<typeof PackageScheduleImport>
export default meta
type Story = StoryObj<typeof meta>

const choosePackage = async (name: string) => {
    const input = document.body.querySelector<HTMLInputElement>("input[type=file]")
    await userEvent.upload(
        input as HTMLInputElement,
        new File(["PK"], name, {type: "application/zip"})
    )
}

/** A colour as drawn over its background: MUI's greys are translucent black. */
const drawn = (color: string, background: string): string => {
    const values: number[] = decomposeColor(color).values
    const base: number[] = decomposeColor(background).values
    const alpha = values[3] ?? 1
    const mix = (index: number) => Math.round(values[index] * alpha + base[index] * (1 - alpha))
    return `rgb(${mix(0)}, ${mix(1)}, ${mix(2)})`
}

/**
 * A later revision updates the planned dates, removes what the package no
 * longer schedules and keeps the tasks people added.
 */
export const LaterRevision: Story = {
    play: async ({args}) => {
        const element = await within(document.body).findByRole("dialog")
        const dialog = within(element)
        await userEvent.type(dialog.getByRole("textbox", {name: "Project name"}), "Plan")
        await choosePackage("delivery.zip")
        const preview = dialog.getByRole("button", {name: "Preview"})
        await expect(preview).toBeEnabled()
        await userEvent.click(preview)
        await expect(await dialog.findByText(/from revision 1 to revision 2/)).toBeVisible()
        await expect(dialog.getByText("1 task added by people is kept.")).toBeVisible()
        await expect(dialog.getByText("Removed")).toBeVisible()
        await userEvent.click(dialog.getByRole("button", {name: "Import schedule"}))
        await expect(args.onImported).toHaveBeenCalledWith(update.project_id)
        // While the import saves, the fields stay disabled, their help stays
        // readable, and the long preview still scrolls by keyboard.
        await expect(dialog.getByRole("textbox", {name: "Project name"})).toBeDisabled()
        await expect(dialog.getByRole("combobox", {name: "Timezone"})).toBeDisabled()
        const paper = getComputedStyle(element).backgroundColor
        for (const help of [
            "Used only when the package has no project yet.",
            "Only needed when the schedule names more than one timezone.",
        ]) {
            const color = drawn(getComputedStyle(dialog.getByText(help)).color, paper)
            await expect(getContrastRatio(color, paper)).toBeGreaterThanOrEqual(4.5)
        }
        const content = dialog.getByRole("region", {
            name: "Plan a configuration package's schedule",
        })
        content.focus()
        await expect(content).toHaveFocus()
        expect(requests.map(([, request]) => Object.keys(request).sort())).toEqual([
            ["applied_task_id", "document_id", "name", "timezone"],
            ["applied_task_id", "document_id", "name", "timezone"],
        ])
    },
}

/** An encrypted delivery is refused before it is uploaded. */
export const EncryptedPackage: Story = {
    play: async () => {
        const dialog = within(await within(document.body).findByRole("dialog"))
        await choosePackage("delivery.ezip")
        const refusal = await dialog.findByText(/encrypted package \(\.ezip\)/)
        // The dialog may still be fading in: the refusal is drawn once it has.
        await waitFor(() => expect(refusal).toBeVisible())
        await expect(dialog.getByRole("button", {name: "Preview"})).toBeDisabled()
    },
}
