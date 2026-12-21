// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useCallback, useEffect, useLayoutEffect, useRef, useState} from "react"
import {Box, Button, Chip, Paper, Popper, Stack, Typography} from "@mui/material"
import AddIcon from "@mui/icons-material/Add"
import FlagOutlinedIcon from "@mui/icons-material/FlagOutlined"
import moment from "moment-timezone"
import {useTranslation} from "react-i18next"
import {
    DAY,
    Edge,
    MAX_TITLE,
    Saved,
    Task,
    TaskKind,
    TaskStatus,
    adjustTask,
    clampDays,
    duration,
    effectiveEdge,
    formatDate,
    formatOffset,
} from "./model"

/** The row ID of a new task's unsaved draft. */
export const NEW_ID = "__new__"

interface Props {
    tasks: Saved<Task>[]
    timezone: string
    /** The open task, or `NEW_ID` for a new task's draft. */
    selected: string | null
    editable: boolean
    /** Tasks with a write in progress; they cannot move again until it returns. */
    pending: string[]
    onSelect: (task: Saved<Task>) => void
    /** Moves a task, or one of its ends, by whole days. */
    onAdjust: (task: Saved<Task>, edge: Edge, days: number) => void
    /** The open draft: its bar shows the draft's title, marked while unsaved. */
    draft?: {id: string; title: string; dirty: boolean} | null
    /** A new task's draft, shown as a ghost row after the saved tasks. */
    ghost?: Task | null
    /** The open task's details, mounted once, right under its row. */
    details?: React.ReactNode
    /** The panel is saving or deleting; adding waits. */
    busy?: boolean
    /** The row whose title is being edited in place. */
    renaming?: string | null
    onRename?: (task: Saved<Task>) => void
    onRenameChange?: (title: string) => void
    onRenameCommit?: () => void
    onRenameCancel?: () => void
    onRenameBlur?: () => void
    onAdd?: (kind: TaskKind) => void
}

/** A pointer press on a bar, before and during a drag. */
interface Gesture {
    id: string
    version: number
    pointerId: number
    x: number
    scrollLeft: number
    edge: Edge
    moved: boolean
    element: HTMLElement
}

const ROW_HEIGHT = 44
const BAR_HEIGHT = 22
const MIN_DAY_WIDTH = 2
const LABEL_CHAR_WIDTH = 7
const LABEL_PADDING = 16
const LABEL_GAP = 6
/** A pointer must travel this far before a press becomes a drag. */
const DRAG_THRESHOLD = 6
/** Bars narrower than this have no resize handles; the editor's dates still work. */
const HANDLE_MIN_BAR = 32
const HANDLE_WIDTH = 8
const TOUCH_HANDLE_WIDTH = 24
const RENAME_MIN_WIDTH = 200
export const STATUS_COLORS: Record<TaskStatus, string> = {
    [TaskStatus.NotStarted]: "#64748B",
    [TaskStatus.InProgress]: "#292F99",
    [TaskStatus.Done]: "#0EB048",
}
export const MILESTONE_COLOR = "#837032"
const UNSAVED_OUTLINE = "2px dashed #0F054C"

const labelWidth = (text: string) => text.length * LABEL_CHAR_WIDTH + LABEL_PADDING

/** Puts an outside label on the side with room, shortening it if neither fits. */
const sideLabel = (text: string, from: number, to: number, total: number) => {
    const after = total - to - LABEL_GAP
    const before = from - LABEL_GAP
    const right = labelWidth(text) <= after || (labelWidth(text) > before && after >= before)
    return right
        ? {left: to + LABEL_GAP, maxWidth: Math.max(0, after - LABEL_GAP)}
        : {right: total - from + LABEL_GAP, maxWidth: Math.max(0, before - LABEL_GAP)}
}

const focusVisible = (element: Element): boolean => {
    try {
        return element.matches(":focus-visible")
    } catch {
        return true
    }
}

/** Modifiers the timeline gives no meaning; the browser and OS keep those keys. */
const foreignModifier = (event: React.KeyboardEvent) =>
    event.altKey || event.ctrlKey || event.metaKey

const useWidth = () => {
    const ref = useRef<HTMLDivElement>(null)
    const [width, setWidth] = useState(0)
    useLayoutEffect(() => {
        const element = ref.current
        if (!element) return
        setWidth(element.clientWidth)
        if (typeof ResizeObserver === "undefined") return
        const observer = new ResizeObserver(() => setWidth(element.clientWidth))
        observer.observe(element)
        return () => observer.disconnect()
    }, [])
    return [ref, width] as const
}

export const Timeline: React.FC<Props> = ({
    tasks,
    timezone,
    selected,
    editable,
    pending,
    onSelect,
    onAdjust,
    draft = null,
    ghost = null,
    details = null,
    busy = false,
    renaming = null,
    onRename,
    onRenameChange,
    onRenameCommit,
    onRenameCancel,
    onRenameBlur,
    onAdd,
}) => {
    const {t} = useTranslation()
    const [container, width] = useWidth()
    const [preview, setPreview] = useState<{id: string; anchor: HTMLElement} | null>(null)
    const [drag, setDrag] = useState<{
        id: string
        edge: Edge
        days: number
        anchor: HTMLElement
    } | null>(null)
    const gesture = useRef<Gesture | null>(null)
    /** Removes the window listeners that a press adds. */
    const detach = useRef<(() => void) | null>(null)
    const suppressClick = useRef(false)
    const buttons = useRef<Map<string, HTMLButtonElement>>(new Map())
    /** Repositions the live readout as the dragged bar changes. */
    const popper = useRef<{update: () => unknown} | null>(null)
    const touch = typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches

    const rows: Saved<Task>[] = ghost
        ? [
              ...tasks,
              {
                  id: NEW_ID,
                  version: 0,
                  updated_at: "",
                  updated_by: "",
                  updated_by_name: "",
                  data: ghost,
              },
          ]
        : tasks

    useEffect(() => {
        if (preview && !rows.some((task) => task.id === preview.id)) setPreview(null)
    }, [preview, rows])

    /** Ends a press or drag without saving anything. */
    const cancelDrag = useCallback(() => {
        const current = gesture.current
        gesture.current = null
        detach.current?.()
        detach.current = null
        setDrag(null)
        if (!current) return
        // The release that may follow is not a click on the bar.
        if (current.moved) suppressClick.current = true
        try {
            if (current.element.hasPointerCapture?.(current.pointerId))
                current.element.releasePointerCapture(current.pointerId)
        } catch {
            // The pointer is already gone.
        }
    }, [])

    /** Ends a press that its pointerup completes. */
    const endDrag = () => {
        gesture.current = null
        detach.current?.()
        detach.current = null
        setDrag(null)
    }

    useEffect(() => () => detach.current?.(), [])

    // A drag is abandoned when its task disappears, is changed by anyone else,
    // starts saving, is being renamed, or the timeline stops being editable.
    useEffect(() => {
        const current = gesture.current
        if (!current) return
        const task = rows.find((row) => row.id === current.id)
        if (
            !editable ||
            !task ||
            task.version !== current.version ||
            pending.includes(current.id) ||
            renaming === current.id
        )
            cancelDrag()
    })

    useLayoutEffect(() => {
        void popper.current?.update()
    }, [drag?.days, drag?.id])

    const instants = rows.flatMap((task) => [
        Date.parse(task.data.start),
        Date.parse(task.data.end ?? task.data.start),
    ])
    const first = instants.length ? Math.min(...instants) : Date.now()
    const last = instants.length ? Math.max(...instants) : first
    const rangeStart = moment.tz(first, timezone).startOf("month")
    const rangeEnd = moment.tz(last, timezone).endOf("month")
    const days = Math.max(1, (rangeEnd.valueOf() - rangeStart.valueOf()) / DAY)
    const dayWidth = Math.max(MIN_DAY_WIDTH, (width || 1) / days)
    const total = days * dayWidth
    const x = (date: string) => ((Date.parse(date) - rangeStart.valueOf()) / DAY) * dayWidth

    const months: Array<{label: string; left: number; width: number}> = []
    for (const month = rangeStart.clone(); month.isBefore(rangeEnd); month.add(1, "month")) {
        const left = ((month.valueOf() - rangeStart.valueOf()) / DAY) * dayWidth
        const next = month.clone().add(1, "month")
        months.push({
            label: month.format("MMM YYYY"),
            left,
            width: ((next.valueOf() - month.valueOf()) / DAY) * dayWidth,
        })
    }
    const weeks: Array<{label: string; left: number}> = []
    const firstMonday = rangeStart.clone().add((8 - rangeStart.isoWeekday()) % 7, "day")
    for (const week = firstMonday; week.isBefore(rangeEnd); week.add(1, "week")) {
        weeks.push({
            label: week.format("D"),
            left: ((week.valueOf() - rangeStart.valueOf()) / DAY) * dayWidth,
        })
    }
    const showWeekNumbers = dayWidth * 7 >= 22

    const titleOf = (task: Saved<Task>) => (draft?.id === task.id ? draft.title : task.data.title)
    const unsavedRow = (task: Saved<Task>) =>
        task.id === NEW_ID || (draft?.id === task.id && draft.dirty)

    const describe = (data: Task, title: string) =>
        data.type === TaskKind.Milestone
            ? t("projects.timeline.milestoneLabel", {
                  title,
                  at: formatDate(data.start, timezone),
                  status: t(`projects.status.${data.status}`),
              })
            : t("projects.timeline.taskLabel", {
                  title,
                  start: formatDate(data.start, timezone),
                  end: formatDate(data.end ?? data.start, timezone),
                  status: t(`projects.status.${data.status}`),
              })

    /** The saved title stays in the name, so the bar is found by what was saved. */
    const taskLabel = (task: Saved<Task>) => {
        const shown = titleOf(task) || t("projects.timeline.untitled")
        if (task.id === NEW_ID)
            return t("projects.timeline.unsavedLabel", {
                label: describe(task.data, shown),
                title: shown,
            })
        const label = describe(task.data, task.data.title)
        return unsavedRow(task) ? t("projects.timeline.unsavedLabel", {label, title: shown}) : label
    }

    const focusSibling = (index: number) => {
        const target = rows[Math.max(0, Math.min(rows.length - 1, index))]
        if (target) buttons.current.get(target.id)?.focus()
    }

    /** Whole days a pointer has travelled, including any scrolling of the timeline. */
    const travelled = (event: React.PointerEvent, origin: Gesture) => {
        const scroll = (container.current?.scrollLeft ?? 0) - origin.scrollLeft
        return event.clientX - origin.x + scroll
    }

    const dragTask = drag ? rows.find((task) => task.id === drag.id) : undefined
    const readout =
        drag && dragTask
            ? {...dragTask, data: adjustTask(dragTask.data, drag.edge, drag.days, timezone)}
            : undefined
    const previewTask =
        readout ?? (preview ? rows.find((task) => task.id === preview.id) : undefined)
    const previewAnchor = drag?.anchor ?? preview?.anchor
    const previewDuration = previewTask ? duration(previewTask.data) : null
    const renameEnabled = editable && Boolean(onRename)

    return (
        <Box component="section" aria-label={t("projects.timeline.title")}>
            <Stack
                direction={{xs: "column", md: "row"}}
                spacing={{xs: 1, md: 2}}
                alignItems={{md: "center"}}
                sx={{mb: 1.5}}
            >
                <Stack direction="row" spacing={2} flexWrap="wrap" useFlexGap sx={{fontSize: 12}}>
                    {Object.values(TaskStatus).map((status) => (
                        <Stack key={status} direction="row" spacing={0.75} alignItems="center">
                            <Box
                                sx={{
                                    width: 14,
                                    height: 10,
                                    borderRadius: 0.5,
                                    bgcolor: STATUS_COLORS[status],
                                }}
                            />
                            <Typography variant="caption">
                                {t(`projects.status.${status}`)}
                            </Typography>
                        </Stack>
                    ))}
                    <Stack direction="row" spacing={0.75} alignItems="center">
                        <Box
                            sx={{
                                width: 9,
                                height: 9,
                                bgcolor: MILESTONE_COLOR,
                                transform: "rotate(45deg)",
                            }}
                        />
                        <Typography variant="caption">{t("projects.type.milestone")}</Typography>
                    </Stack>
                </Stack>
                <Typography
                    variant="caption"
                    color="text.secondary"
                    sx={{ml: {md: "auto"}}}
                    id="projects-timeline-help"
                >
                    {t(
                        touch
                            ? editable
                                ? "projects.timeline.touchEditHelp"
                                : "projects.timeline.touchViewHelp"
                            : editable
                              ? "projects.timeline.editHelp"
                              : "projects.timeline.viewHelp"
                    )}
                </Typography>
            </Stack>
            {editable && onAdd && (
                <Stack direction="row" spacing={1} flexWrap="wrap" useFlexGap sx={{mb: 1}}>
                    <Button
                        size="small"
                        startIcon={<AddIcon />}
                        disabled={busy}
                        onClick={() => onAdd(TaskKind.Task)}
                    >
                        {t("projects.timeline.addTask")}
                    </Button>
                    <Button
                        size="small"
                        startIcon={<FlagOutlinedIcon />}
                        disabled={busy}
                        onClick={() => onAdd(TaskKind.Milestone)}
                    >
                        {t("projects.timeline.addMilestone")}
                    </Button>
                </Stack>
            )}
            <Box
                ref={container}
                sx={{
                    border: 1,
                    borderColor: "divider",
                    borderRadius: 1,
                    bgcolor: "background.paper",
                    overflowX: "auto",
                    overflowY: "hidden",
                    // Scroll inside; never widen the page to the timeline's length.
                    width: "100%",
                    contain: "inline-size",
                }}
            >
                <Box sx={{position: "relative", width: total, minWidth: "100%"}}>
                    <Box
                        aria-hidden
                        sx={{
                            height: 56,
                            borderBottom: 1,
                            borderColor: "divider",
                            position: "relative",
                        }}
                    >
                        {months.map((month) => (
                            <Typography
                                key={month.label}
                                variant="caption"
                                sx={{
                                    position: "absolute",
                                    left: month.left,
                                    width: month.width,
                                    height: 28,
                                    px: 1,
                                    lineHeight: "28px",
                                    fontWeight: 500,
                                    borderRight: 1,
                                    borderBottom: 1,
                                    borderColor: "divider",
                                    boxSizing: "border-box",
                                    overflow: "hidden",
                                    whiteSpace: "nowrap",
                                }}
                            >
                                {month.label}
                            </Typography>
                        ))}
                        {showWeekNumbers &&
                            weeks.map((week) => (
                                <Typography
                                    key={week.left}
                                    variant="caption"
                                    color="text.secondary"
                                    sx={{
                                        position: "absolute",
                                        top: 28,
                                        left: week.left + 4,
                                        lineHeight: "28px",
                                        fontSize: 11,
                                    }}
                                >
                                    {week.label}
                                </Typography>
                            ))}
                    </Box>
                    <Box
                        aria-hidden
                        sx={{
                            position: "absolute",
                            top: 56,
                            bottom: 0,
                            left: 0,
                            right: 0,
                            pointerEvents: "none",
                        }}
                    >
                        {weeks.map((week) => (
                            <Box
                                key={week.left}
                                sx={{
                                    position: "absolute",
                                    top: 0,
                                    bottom: 0,
                                    left: week.left,
                                    borderLeft: "1px solid",
                                    borderColor: "grey.200",
                                }}
                            />
                        ))}
                    </Box>
                    <Box
                        role="list"
                        aria-label={t("projects.timeline.tasks", {count: tasks.length})}
                    >
                        {rows.map((task, index) => {
                            const isGhost = task.id === NEW_ID
                            const dragged = drag?.id === task.id
                            // While dragging, the bar is drawn where it will be saved.
                            const data =
                                drag && drag.id === task.id
                                    ? adjustTask(task.data, drag.edge, drag.days, timezone)
                                    : task.data
                            const title = titleOf(task)
                            const unsaved = unsavedRow(task)
                            const left = x(data.start)
                            const milestone = data.type === TaskKind.Milestone
                            const barWidth = milestone
                                ? 0
                                : Math.max(8, x(data.end ?? data.start) - left)
                            const shownTitle = unsaved
                                ? `${title || t("projects.timeline.untitled")} · ${t("projects.timeline.unsaved")}`
                                : title
                            const inside = !milestone && barWidth >= labelWidth(shownTitle)
                            const outsideText = milestone
                                ? `${shownTitle} · ${moment(data.start).tz(timezone).format("HH:mm")}`
                                : shownTitle
                            const outside = inside
                                ? null
                                : sideLabel(
                                      outsideText,
                                      milestone ? left - 9 : left,
                                      milestone ? left + 9 : left + barWidth,
                                      total
                                  )
                            const isSelected = selected === task.id
                            const isPending = pending.includes(task.id)
                            const isRenaming = editable && renaming === task.id
                            const showHandles =
                                editable &&
                                !milestone &&
                                !isPending &&
                                (touch
                                    ? isSelected && barWidth >= TOUCH_HANDLE_WIDTH * 2 + 8
                                    : barWidth >= HANDLE_MIN_BAR)
                            const handleWidth = touch ? TOUCH_HANDLE_WIDTH : HANDLE_WIDTH
                            const renameWidth = Math.max(barWidth, RENAME_MIN_WIDTH)
                            const showDetails = Boolean(details) && isSelected
                            return (
                                <Box
                                    key={task.id}
                                    role="listitem"
                                    sx={{
                                        position: "relative",
                                        minHeight: ROW_HEIGHT,
                                        borderBottom: 1,
                                        borderColor: "divider",
                                        bgcolor: isSelected
                                            ? "rgba(67, 227, 161, 0.14)"
                                            : "transparent",
                                    }}
                                >
                                    {isRenaming ? (
                                        <Box
                                            component="input"
                                            type="text"
                                            autoFocus
                                            data-rename={task.id}
                                            aria-label={t("projects.timeline.renameLabel", {
                                                title:
                                                    task.data.title ||
                                                    t("projects.timeline.untitled"),
                                            })}
                                            value={title}
                                            maxLength={MAX_TITLE}
                                            onChange={(
                                                event: React.ChangeEvent<HTMLInputElement>
                                            ) => onRenameChange?.(event.target.value)}
                                            onKeyDown={(
                                                event: React.KeyboardEvent<HTMLInputElement>
                                            ) => {
                                                if (event.nativeEvent.isComposing) return
                                                if (event.key === "Enter") {
                                                    event.preventDefault()
                                                    onRenameCommit?.()
                                                } else if (event.key === "Escape") {
                                                    event.preventDefault()
                                                    event.stopPropagation()
                                                    onRenameCancel?.()
                                                }
                                            }}
                                            onBlur={() => onRenameBlur?.()}
                                            sx={{
                                                position: "absolute",
                                                top: (ROW_HEIGHT - 28) / 2,
                                                left: Math.max(
                                                    0,
                                                    Math.min(
                                                        milestone ? left - 9 : left,
                                                        total - renameWidth
                                                    )
                                                ),
                                                width: renameWidth,
                                                height: 28,
                                                boxSizing: "border-box",
                                                px: 1,
                                                font: "inherit",
                                                fontSize: 13,
                                                border: "2px solid #0F054C",
                                                borderRadius: 1,
                                                bgcolor: "background.paper",
                                                color: "text.primary",
                                                zIndex: 2,
                                            }}
                                        />
                                    ) : (
                                        <Box
                                            component="button"
                                            type="button"
                                            ref={(element: HTMLButtonElement | null) => {
                                                if (element) buttons.current.set(task.id, element)
                                                else buttons.current.delete(task.id)
                                            }}
                                            data-task={task.id}
                                            aria-label={taskLabel(task)}
                                            aria-describedby="projects-timeline-help"
                                            aria-current={isSelected ? "true" : undefined}
                                            aria-busy={isPending || undefined}
                                            aria-keyshortcuts={
                                                editable
                                                    ? `ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight${renameEnabled ? " F2" : ""}`
                                                    : undefined
                                            }
                                            onPointerEnter={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                if (
                                                    event.pointerType !== "touch" &&
                                                    !gesture.current
                                                )
                                                    setPreview({
                                                        id: task.id,
                                                        anchor: event.currentTarget,
                                                    })
                                            }}
                                            onPointerLeave={() => setPreview(null)}
                                            onFocus={(
                                                event: React.FocusEvent<HTMLButtonElement>
                                            ) => {
                                                if (focusVisible(event.currentTarget))
                                                    setPreview({
                                                        id: task.id,
                                                        anchor: event.currentTarget,
                                                    })
                                            }}
                                            onBlur={() => setPreview(null)}
                                            onClick={() => {
                                                if (suppressClick.current) {
                                                    suppressClick.current = false
                                                    return
                                                }
                                                setPreview(null)
                                                onSelect(task)
                                            }}
                                            onDoubleClick={() => {
                                                if (renameEnabled && !isPending) onRename?.(task)
                                            }}
                                            onKeyDown={(
                                                event: React.KeyboardEvent<HTMLButtonElement>
                                            ) => {
                                                // A key press is never the end of a drag.
                                                suppressClick.current = false
                                                if (event.key === "Escape") {
                                                    if (gesture.current) {
                                                        event.stopPropagation()
                                                        cancelDrag()
                                                    } else if (preview) {
                                                        event.stopPropagation()
                                                        setPreview(null)
                                                    }
                                                    return
                                                }
                                                if (foreignModifier(event)) return
                                                if (
                                                    event.key === "ArrowDown" ||
                                                    event.key === "ArrowUp"
                                                ) {
                                                    event.preventDefault()
                                                    focusSibling(
                                                        index + (event.key === "ArrowDown" ? 1 : -1)
                                                    )
                                                } else if (
                                                    renameEnabled &&
                                                    event.key === "F2" &&
                                                    !event.shiftKey
                                                ) {
                                                    event.preventDefault()
                                                    if (!isPending) onRename?.(task)
                                                } else if (
                                                    editable &&
                                                    (event.key === "ArrowLeft" ||
                                                        event.key === "ArrowRight")
                                                ) {
                                                    event.preventDefault()
                                                    if (isPending) return
                                                    onAdjust(
                                                        task,
                                                        event.shiftKey ? "end" : "move",
                                                        event.key === "ArrowLeft" ? -1 : 1
                                                    )
                                                }
                                            }}
                                            onPointerDown={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                suppressClick.current = false
                                                if (
                                                    !editable ||
                                                    event.button !== 0 ||
                                                    event.isPrimary === false ||
                                                    isPending ||
                                                    gesture.current
                                                )
                                                    return
                                                const handle = (
                                                    event.target as HTMLElement
                                                ).closest?.("[data-edge]")
                                                const requested =
                                                    (handle?.getAttribute("data-edge") as
                                                        | Edge
                                                        | null
                                                        | undefined) ??
                                                    (event.shiftKey ? "end" : "move")
                                                gesture.current = {
                                                    id: task.id,
                                                    version: task.version,
                                                    pointerId: event.pointerId,
                                                    x: event.clientX,
                                                    scrollLeft: container.current?.scrollLeft ?? 0,
                                                    edge: effectiveEdge(task.data, requested),
                                                    moved: false,
                                                    element: event.currentTarget,
                                                }
                                                const onKey = (key: KeyboardEvent) => {
                                                    if (key.key !== "Escape") return
                                                    key.preventDefault()
                                                    key.stopPropagation()
                                                    cancelDrag()
                                                }
                                                window.addEventListener("keydown", onKey, true)
                                                window.addEventListener("blur", cancelDrag)
                                                detach.current?.()
                                                detach.current = () => {
                                                    window.removeEventListener(
                                                        "keydown",
                                                        onKey,
                                                        true
                                                    )
                                                    window.removeEventListener("blur", cancelDrag)
                                                }
                                                event.currentTarget.setPointerCapture?.(
                                                    event.pointerId
                                                )
                                            }}
                                            onPointerMove={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                const origin = gesture.current
                                                if (
                                                    !origin ||
                                                    origin.id !== task.id ||
                                                    origin.pointerId !== event.pointerId
                                                )
                                                    return
                                                const dx = travelled(event, origin)
                                                if (!origin.moved && Math.abs(dx) < DRAG_THRESHOLD)
                                                    return
                                                origin.moved = true
                                                setPreview(null)
                                                const shift = clampDays(
                                                    task.data,
                                                    origin.edge,
                                                    Math.round(dx / dayWidth)
                                                )
                                                setDrag((previous) =>
                                                    previous?.id === task.id &&
                                                    previous.days === shift
                                                        ? previous
                                                        : {
                                                              id: task.id,
                                                              edge: origin.edge,
                                                              days: shift,
                                                              anchor: origin.element,
                                                          }
                                                )
                                            }}
                                            onPointerCancel={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                if (gesture.current?.pointerId === event.pointerId)
                                                    cancelDrag()
                                            }}
                                            onLostPointerCapture={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                // Capture lost without a pointerup: never save.
                                                if (gesture.current?.pointerId === event.pointerId)
                                                    cancelDrag()
                                            }}
                                            onPointerUp={(
                                                event: React.PointerEvent<HTMLButtonElement>
                                            ) => {
                                                const origin = gesture.current
                                                if (
                                                    !origin ||
                                                    origin.id !== task.id ||
                                                    origin.pointerId !== event.pointerId
                                                )
                                                    return
                                                endDrag()
                                                if (!origin.moved) return
                                                suppressClick.current = true
                                                const shift = clampDays(
                                                    task.data,
                                                    origin.edge,
                                                    Math.round(travelled(event, origin) / dayWidth)
                                                )
                                                if (shift) onAdjust(task, origin.edge, shift)
                                            }}
                                            sx={{
                                                "position": "absolute",
                                                "top": milestone
                                                    ? 13
                                                    : (ROW_HEIGHT - BAR_HEIGHT) / 2,
                                                "left": milestone ? left - 9 : left,
                                                "width": milestone ? 18 : barWidth,
                                                "height": milestone ? 18 : BAR_HEIGHT,
                                                "transform": milestone ? "rotate(45deg)" : "none",
                                                "p": 0,
                                                "px": inside ? 1 : 0,
                                                "border": 0,
                                                "borderRadius": milestone ? "2px" : 1,
                                                "bgcolor": milestone
                                                    ? MILESTONE_COLOR
                                                    : STATUS_COLORS[data.status],
                                                "color": "common.white",
                                                "font": "inherit",
                                                "fontSize": 12,
                                                "lineHeight": `${BAR_HEIGHT}px`,
                                                "textAlign": "left",
                                                "whiteSpace": "nowrap",
                                                "overflow": "hidden",
                                                "textOverflow": "ellipsis",
                                                "cursor": editable ? "grab" : "pointer",
                                                "touchAction": editable ? "pan-y" : "auto",
                                                "outline": unsaved ? UNSAVED_OUTLINE : "none",
                                                "outlineOffset": unsaved ? 1 : 0,
                                                "boxShadow": isSelected
                                                    ? "0 0 0 2px #fff, 0 0 0 4px #0F054C"
                                                    : "none",
                                                "opacity": dragged || isGhost ? 0.85 : 1,
                                                "&:focus-visible": {
                                                    outline: "3px solid #43E3A1",
                                                    outlineOffset: 2,
                                                },
                                                "& [data-edge]": {
                                                    opacity: touch ? 1 : 0,
                                                },
                                                "&:hover [data-edge], &:focus-visible [data-edge]":
                                                    {opacity: 1},
                                            }}
                                        >
                                            {showHandles &&
                                                (["start", "end"] as const).map((edge) => (
                                                    <Box
                                                        key={edge}
                                                        component="span"
                                                        aria-hidden
                                                        data-edge={edge}
                                                        title={t(
                                                            edge === "start"
                                                                ? "projects.timeline.resizeStart"
                                                                : "projects.timeline.resizeEnd"
                                                        )}
                                                        sx={{
                                                            "position": "absolute",
                                                            "top": 0,
                                                            "bottom": 0,
                                                            [edge === "start" ? "left" : "right"]:
                                                                0,
                                                            "width": handleWidth,
                                                            "cursor": "ew-resize",
                                                            "touchAction": "none",
                                                            "&::after": {
                                                                content: '""',
                                                                position: "absolute",
                                                                top: 5,
                                                                bottom: 5,
                                                                left: "50%",
                                                                width: 2,
                                                                ml: "-1px",
                                                                borderRadius: 1,
                                                                bgcolor: "rgba(255,255,255,0.8)",
                                                            },
                                                        }}
                                                    />
                                                ))}
                                            {inside ? shownTitle : null}
                                        </Box>
                                    )}
                                    {outside && !isRenaming && (
                                        <Typography
                                            aria-hidden
                                            variant="caption"
                                            sx={{
                                                position: "absolute",
                                                top: 12,
                                                ...outside,
                                                color: "text.primary",
                                                whiteSpace: "nowrap",
                                                overflow: "hidden",
                                                textOverflow: "ellipsis",
                                                pointerEvents: "none",
                                                fontStyle: unsaved ? "italic" : "normal",
                                            }}
                                        >
                                            {outsideText}
                                        </Typography>
                                    )}
                                    {showDetails && (
                                        <>
                                            <Box aria-hidden sx={{height: ROW_HEIGHT}} />
                                            <Box
                                                data-testid="projects-anchored-details"
                                                sx={{
                                                    // Stays in view while the chart scrolls sideways.
                                                    position: "sticky",
                                                    left: 0,
                                                    width: width || "100%",
                                                    maxWidth: "100%",
                                                    boxSizing: "border-box",
                                                    zIndex: 1,
                                                    p: {xs: 1, md: 1.5},
                                                    bgcolor: "background.default",
                                                    borderTop: 1,
                                                    borderColor: "divider",
                                                }}
                                            >
                                                {details}
                                            </Box>
                                        </>
                                    )}
                                </Box>
                            )
                        })}
                    </Box>
                    {details && !rows.some((task) => task.id === selected) && (
                        // The open task is gone (deleted elsewhere): its draft and any
                        // guard stay visible here, still the one details section.
                        <Box
                            data-testid="projects-anchored-details"
                            sx={{
                                position: "sticky",
                                left: 0,
                                width: width || "100%",
                                maxWidth: "100%",
                                boxSizing: "border-box",
                                p: {xs: 1, md: 1.5},
                                bgcolor: "background.default",
                                borderBottom: 1,
                                borderColor: "divider",
                            }}
                        >
                            {details}
                        </Box>
                    )}
                    {!rows.length && (
                        <Typography sx={{p: 3}} color="text.secondary">
                            {t("projects.timeline.empty")}
                        </Typography>
                    )}
                </Box>
            </Box>
            <Popper
                open={Boolean(previewTask && previewAnchor)}
                anchorEl={previewAnchor}
                popperRef={(instance: {update: () => unknown} | null) => {
                    popper.current = instance
                }}
                placement="bottom-start"
                sx={{zIndex: 1300, pointerEvents: "none"}}
                aria-hidden
            >
                {previewTask && (
                    <Paper
                        elevation={6}
                        sx={{p: 1.5, mt: 1, maxWidth: 280}}
                        data-testid="projects-task-preview"
                    >
                        <Typography variant="subtitle2" color="primary">
                            {titleOf(previewTask) || t("projects.timeline.untitled")}
                        </Typography>
                        <Stack
                            direction="row"
                            spacing={1}
                            alignItems="center"
                            flexWrap="wrap"
                            useFlexGap
                            sx={{my: 0.75}}
                        >
                            <Chip
                                size="small"
                                label={t(`projects.status.${previewTask.data.status}`)}
                            />
                            {previewTask.data.source && (
                                <Chip
                                    size="small"
                                    variant="outlined"
                                    label={t("projects.timeline.fromSchedule")}
                                />
                            )}
                            <Typography variant="caption" color="text.secondary">
                                {previewDuration
                                    ? (["days", "hours", "minutes"] as const)
                                          .filter((unit) => previewDuration[unit] > 0)
                                          .map((unit) =>
                                              t(`projects.units.${unit}`, {
                                                  count: previewDuration[unit],
                                              })
                                          )
                                          .join(" ") || t("projects.units.minutes", {count: 0})
                                    : t("projects.type.milestone")}
                            </Typography>
                        </Stack>
                        <Typography variant="body2" sx={{fontVariantNumeric: "tabular-nums"}}>
                            {formatDate(previewTask.data.start, timezone)}
                            {previewTask.data.end && (
                                <>
                                    {" "}
                                    →<br />
                                    {formatDate(previewTask.data.end, timezone)}
                                </>
                            )}{" "}
                            <Typography component="span" variant="caption" color="text.secondary">
                                (UTC{formatOffset(previewTask.data.start, timezone)})
                            </Typography>
                        </Typography>
                        <Typography
                            variant="caption"
                            color="text.secondary"
                            sx={{display: "block", mt: 0.75}}
                        >
                            {t(
                                readout
                                    ? "projects.timeline.dragReadout"
                                    : editable
                                      ? "projects.timeline.previewEdit"
                                      : "projects.timeline.previewView"
                            )}
                        </Typography>
                    </Paper>
                )}
            </Popper>
        </Box>
    )
}
