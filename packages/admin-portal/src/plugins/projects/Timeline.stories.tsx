// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {Paper, Typography} from "@mui/material"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {NEW_ID, Timeline} from "./Timeline"
import {TaskKind, newTask} from "./model"
import {STORY_TIMEZONE, projectsBackend} from "./__stories__/projectsFixture"

const tasks = projectsBackend().tasks()

const meta = {
    title: "Admin/Plugins/Timeline",
    component: Timeline,
    args: {
        tasks,
        timezone: STORY_TIMEZONE,
        selected: null,
        editable: true,
        pending: [],
        onSelect: fn(),
        onAdjust: fn(),
        onRename: fn(),
        onRenameChange: fn(),
        onRenameCommit: fn(),
        onRenameCancel: fn(),
        onRenameBlur: fn(),
        onAdd: fn(),
    },
} satisfies Meta<typeof Timeline>
export default meta
type Story = StoryObj<typeof meta>

/** Keyboard focus shows the same short preview as pointing; arrows move by 24 hours. */
export const KeyboardPreviewAndMove: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(within(canvas.getByRole("list")).getAllByRole("listitem")).toHaveLength(7)
        const ert = canvas.getByRole("button", {name: /^Election Readiness Test \(ERT\), /})
        ert.focus()
        await userEvent.keyboard("{ArrowRight}")
        expect(args.onAdjust).toHaveBeenCalledWith(
            expect.objectContaining({id: tasks[1].id}),
            "move",
            1
        )
        await userEvent.keyboard("{Shift>}{ArrowLeft}{/Shift}")
        expect(args.onAdjust).toHaveBeenLastCalledWith(
            expect.objectContaining({id: tasks[1].id}),
            "end",
            -1
        )
        await userEvent.keyboard("{ArrowDown}")
        await expect(canvas.getByRole("button", {name: /^Test voting, /})).toHaveFocus()
        await userEvent.keyboard("{Enter}")
        expect(args.onSelect).toHaveBeenCalledWith(expect.objectContaining({id: tasks[2].id}))
    },
}

/** Pointing at a task shows its status, duration and dates in the project's timezone. */
export const HoverPreview: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.hover(canvas.getByRole("button", {name: /^Voting, /}))
        const preview = await within(document.body).findByTestId("projects-task-preview")
        await expect(within(preview).getByText("12 h")).toBeVisible()
        await expect(within(preview).getByText(/2028-05-08 07:00/)).toBeVisible()
    },
}

/**
 * F2 renames. Keys with Alt, Ctrl or Meta stay with the browser and the OS:
 * Alt+← is Back in most browsers, so it never moves a task.
 */
export const RenameKeyAndForeignModifiers: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const voting = canvas.getByRole("button", {name: /^Test voting, /})
        voting.focus()
        await userEvent.keyboard("{Alt>}{ArrowLeft}{/Alt}")
        await userEvent.keyboard("{Alt>}{Shift>}{ArrowRight}{/Shift}{/Alt}")
        await userEvent.keyboard("{Control>}{ArrowRight}{/Control}")
        expect(args.onAdjust).not.toHaveBeenCalled()
        await userEvent.keyboard("{F2}")
        expect(args.onRename).toHaveBeenCalledWith(expect.objectContaining({id: tasks[2].id}))
    },
}

/** Wide bars show start and end handles; dragging the start handle resizes the start only. */
export const ResizeHandles: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const enrollment = canvas.getByRole("button", {name: /^Enrollment, /})
        const start = enrollment.querySelector<HTMLElement>('[data-edge="start"]')
        await expect(start).not.toBeNull()
        await expect(enrollment.querySelector('[data-edge="end"]')).not.toBeNull()
        // A milestone has no handles: it only moves.
        const milestone = canvas.getByRole("button", {name: /^Initialization, /})
        await expect(milestone.querySelector("[data-edge]")).toBeNull()
        const box = start!.getBoundingClientRect()
        const y = box.top + box.height / 2
        await userEvent.pointer([
            {keys: "[MouseLeft>]", target: start!, coords: {clientX: box.left + 2, clientY: y}},
            {target: start!, coords: {clientX: box.left - 60, clientY: y}},
            {keys: "[/MouseLeft]", target: start!, coords: {clientX: box.left - 60, clientY: y}},
        ])
        await waitFor(() =>
            expect(args.onAdjust).toHaveBeenCalledWith(
                expect.objectContaining({id: tasks[0].id}),
                "start",
                expect.any(Number)
            )
        )
        const [, , days] = (args.onAdjust as ReturnType<typeof fn>).mock.calls[0]
        await expect(days).toBeLessThan(0)
        // The release ends the drag; it does not also open the task.
        expect(args.onSelect).not.toHaveBeenCalled()
    },
}

/** Escape during a drag puts the bar back and saves nothing. */
export const EscapeCancelsDrag: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const voting = canvas.getByRole("button", {name: /^Test voting, /})
        const box = voting.getBoundingClientRect()
        const y = box.top + box.height / 2
        const x = box.left + box.width / 2
        await userEvent.pointer([
            {keys: "[MouseLeft>]", target: voting, coords: {clientX: x, clientY: y}},
            {target: voting, coords: {clientX: x + 80, clientY: y}},
        ])
        await userEvent.keyboard("{Escape}")
        await userEvent.pointer({
            keys: "[/MouseLeft]",
            target: voting,
            coords: {clientX: x + 80, clientY: y},
        })
        expect(args.onAdjust).not.toHaveBeenCalled()
        await expect(voting.getBoundingClientRect().left).toBeCloseTo(box.left, 0)
    },
}

/** The open draft's title is edited on its bar; the details stay mounted under it. */
export const Renaming: Story = {
    args: {
        selected: tasks[2].id,
        renaming: tasks[2].id,
        draft: {id: tasks[2].id, title: "Test voting (dry run)", dirty: true},
        details: (
            <Paper variant="outlined" sx={{p: 2}}>
                <Typography>Task details</Typography>
            </Paper>
        ),
    },
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const input = canvas.getByRole("textbox", {name: /Test voting/})
        await expect(input).toHaveFocus()
        await expect(input).toHaveValue("Test voting (dry run)")
        await userEvent.keyboard("{Enter}")
        expect(args.onRenameCommit).toHaveBeenCalled()
        await userEvent.keyboard("{Escape}")
        expect(args.onRenameCancel).toHaveBeenCalled()
        // The details follow the renamed row, inside the chart.
        const row = input.closest('[role="listitem"]') as HTMLElement
        await expect(within(row).getByText("Task details")).toBeVisible()
    },
}

/** A new draft is a ghost row at the end, its details under it; adding comes from the chart. */
export const GhostRow: Story = {
    args: {
        selected: NEW_ID,
        ghost: newTask(STORY_TIMEZONE, 7, TaskKind.Milestone, "2028-05-09T09:00:00+08:00"),
        draft: {id: NEW_ID, title: "Results canvass", dirty: true},
        details: (
            <Paper variant="outlined" sx={{p: 2}}>
                <Typography>Add task</Typography>
            </Paper>
        ),
    },
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const ghost = canvas.getByRole("button", {name: /Results canvass/})
        await expect(ghost).toHaveAttribute("aria-current", "true")
        const row = ghost.closest('[role="listitem"]') as HTMLElement
        await expect(within(row).getByText("Add task")).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "New milestone"}))
        expect(args.onAdd).toHaveBeenCalledWith(TaskKind.Milestone)
    },
}

/** Read-only: tasks can be selected and previewed, never moved, resized, renamed or added. */
export const ReadOnly: Story = {
    args: {editable: false, selected: tasks[3].id},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const ftl = canvas.getByRole("button", {name: /^Final Testing and Lockdown \(FTL\), /})
        await expect(ftl).toHaveAttribute("aria-current", "true")
        ftl.focus()
        await userEvent.keyboard("{ArrowRight}")
        await userEvent.keyboard("{F2}")
        await userEvent.dblClick(ftl)
        expect(args.onAdjust).not.toHaveBeenCalled()
        expect(args.onRename).not.toHaveBeenCalled()
        await expect(canvasElement.querySelector("[data-edge]")).toBeNull()
        expect(canvas.queryByRole("button", {name: "New task"})).toBeNull()
        await expect(canvas.getByText(/Select it to see its details below/)).toBeVisible()
    },
}
