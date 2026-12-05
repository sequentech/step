// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Layout pieces of the configuration package page: the compact status header,
// the inner rail (Overview, the sections in apply order and Projects, Signing
// trust, History), section badges, the package options, the run's stages and
// the tenant receipt.
// Presentation only: every action is passed in by the page, which keeps its gates.

import React, {useId, useState} from "react"
import {
    Box,
    Button,
    ButtonBase,
    Checkbox,
    Chip,
    Divider,
    FormControlLabel,
    IconButton,
    List,
    ListItemButton,
    ListSubheader,
    Menu,
    MenuItem,
    Paper,
    Stack,
    Tooltip,
    Typography,
} from "@mui/material"
import type {ChipProps} from "@mui/material"
import InfoOutlinedIcon from "@mui/icons-material/InfoOutlined"
import MoreHorizIcon from "@mui/icons-material/MoreHoriz"
import {useTranslation} from "react-i18next"
import {
    NEEDS_EVENT,
    PACKAGE_SECTIONS,
    safeText,
    type ImportSelection,
    type PackageRequirements,
    type PackageSection,
    type ProjectsChoice,
    type ProjectsView,
} from "./configurationPackage"
import type {PackageImportPhase} from "./PackageImportWorkflow"
import {
    PROJECTS_ROW,
    type AppliedReceipt,
    type RunStage,
    type SectionBadge,
    type SectionRow,
} from "./packageOverview"

/** The Projects (Gantt) row is a ninth presentation tab, not a package section. */
export type HubTab = "overview" | PackageSection | typeof PROJECTS_ROW | "trust" | "history"

export const isSectionTab = (tab: HubTab): tab is PackageSection =>
    (PACKAGE_SECTIONS as readonly string[]).includes(tab)

const BADGE_COLOR: Record<SectionBadge, ChipProps["color"]> = {
    applied: "success",
    unchanged: "default",
    willChange: "info",
    blocked: "warning",
    missing: "warning",
    notInPackage: "default",
    skipped: "default",
    failed: "error",
    notConfirmed: "warning",
    applying: "info",
    waiting: "default",
    notStarted: "default",
    notRun: "default",
}

export const SectionBadgeChip: React.FC<{badge: SectionBadge}> = ({badge}) => {
    const {t} = useTranslation()
    return (
        <Chip
            size="small"
            color={BADGE_COLOR[badge]}
            variant={badge === "applied" || badge === "failed" ? "filled" : "outlined"}
            label={String(t(`configurationPackage.hub.badge.${badge}`))}
            data-badge={badge}
            sx={{
                "blockSize": "auto",
                "&.MuiChip-outlined": {color: "text.primary"},
                "& .MuiChip-label": {whiteSpace: "normal"},
            }}
        />
    )
}

const PHASE_COLOR: Record<PackageImportPhase, ChipProps["color"]> = {
    waitingForTrust: "default",
    trustBlocked: "warning",
    choose: "default",
    starting: "info",
    previewing: "info",
    previewBlocked: "warning",
    previewAgain: "warning",
    review: "info",
    applying: "info",
    complete: "success",
    attention: "error",
}

/** Compact header: the phase, the signing trust summary and the page's actions. */
export const PackageStatusHeader: React.FC<{
    phase: PackageImportPhase
    /** The phase's help text key, when not its plain `help`. */
    helpKey?: string
    trust: {label: string; detail?: string}
    /** Id for the trust line, so a disabled import can point at the reason. */
    trustTextId?: string
    onTrust: () => void
    actions: React.ReactNode
    menu: {label: string; onClick: () => void; disabled?: boolean; testId?: string}[]
    children?: React.ReactNode
}> = ({phase, helpKey = "help", trust, trustTextId, onTrust, actions, menu, children}) => {
    const {t} = useTranslation()
    const titleId = useId()
    const menuId = useId()
    const [anchor, setAnchor] = useState<HTMLElement | null>(null)
    const color = PHASE_COLOR[phase]
    return (
        <Paper
            component="section"
            variant="outlined"
            aria-labelledby={titleId}
            data-testid="package-workflow"
            data-phase={phase}
            sx={{
                p: 1.5,
                pl: 2,
                display: "flex",
                flexWrap: {xs: "wrap", md: "nowrap"},
                alignItems: "center",
                columnGap: 2,
                rowGap: 1.5,
                borderInlineStart: 4,
                borderInlineStartColor: color === "default" ? "divider" : `${color as string}.main`,
            }}
        >
            <Box sx={{flex: "1 1 320px", minWidth: 0}}>
                <Typography id={titleId} variant="subtitle1" component="h3" sx={{fontWeight: 500}}>
                    {t(`configurationPackage.workflow.phases.${phase}.title`)}
                </Typography>
                <Typography variant="body2" color="text.secondary">
                    {t(`configurationPackage.workflow.phases.${phase}.${helpKey}`)}
                </Typography>
            </Box>
            <Divider orientation="vertical" flexItem sx={{display: {xs: "none", md: "block"}}} />
            {/* A neutral outlined tile, not a themed Button: the admin theme fills those navy. */}
            <ButtonBase
                onClick={onTrust}
                data-testid="package-trust-summary"
                aria-label={`${t("configurationPackage.hub.trustLabel")}: ${trust.label}`}
                sx={{
                    "flex": "0 0 auto",
                    "display": {xs: "none", md: "flex"},
                    "flexDirection": "column",
                    "alignItems": "flex-start",
                    "textAlign": "start",
                    "minWidth": 200,
                    "px": 1.5,
                    "py": 0.75,
                    "border": 1,
                    "borderColor": "divider",
                    "borderRadius": 1,
                    "bgcolor": "background.paper",
                    "color": "text.primary",
                    "&:hover": {bgcolor: "action.hover"},
                    "&.Mui-focusVisible": {
                        outline: (theme) => `2px solid ${theme.palette.primary.main}`,
                        outlineOffset: 2,
                    },
                }}
            >
                <Typography variant="overline" color="text.secondary" sx={{lineHeight: 1.6}}>
                    {t("configurationPackage.hub.trustLabel")}
                </Typography>
                <Typography id={trustTextId} variant="body2" color="text.primary">
                    {trust.label}
                </Typography>
                {trust.detail && (
                    <Typography
                        variant="caption"
                        color="text.secondary"
                        sx={{fontFamily: "monospace"}}
                    >
                        {trust.detail}
                    </Typography>
                )}
            </ButtonBase>
            <Divider orientation="vertical" flexItem sx={{display: {xs: "none", md: "block"}}} />
            <Stack
                direction="row"
                spacing={1}
                sx={{
                    flex: {xs: "1 1 100%", md: "0 0 auto"},
                    alignItems: "center",
                    justifyContent: "flex-end",
                    flexWrap: "wrap",
                    rowGap: 1,
                }}
            >
                {actions}
                <IconButton
                    aria-label={String(t("configurationPackage.hub.actions.more"))}
                    aria-haspopup="menu"
                    aria-controls={anchor ? menuId : undefined}
                    aria-expanded={anchor ? "true" : "false"}
                    onClick={(event) => setAnchor(event.currentTarget)}
                    sx={{border: 1, borderColor: "divider", borderRadius: 1}}
                >
                    <MoreHorizIcon fontSize="small" />
                </IconButton>
                <Menu id={menuId} anchorEl={anchor} open={!!anchor} onClose={() => setAnchor(null)}>
                    {menu.map((item) => (
                        <MenuItem
                            key={item.label}
                            disabled={item.disabled}
                            data-testid={item.testId}
                            onClick={() => {
                                setAnchor(null)
                                item.onClick()
                            }}
                        >
                            {item.label}
                        </MenuItem>
                    ))}
                </Menu>
            </Stack>
            {children && <Box sx={{flex: "1 1 100%", minWidth: 0}}>{children}</Box>}
        </Paper>
    )
}

/** Overview, the sections in apply order and Projects, then Signing trust and History. */
export const PackageRail: React.FC<{
    tab: HubTab
    onTab: (tab: HubTab) => void
    sections: SectionRow[]
    /** The Projects row's badge; absent leaves the row out (older callers). */
    projects?: SectionBadge
    trustBlocked: boolean
}> = ({tab, onTab, sections, projects, trustBlocked}) => {
    const {t} = useTranslation()
    const item = (id: HubTab, label: string, lead: React.ReactNode, trail?: React.ReactNode) => (
        <ListItemButton
            key={id}
            selected={tab === id}
            aria-current={tab === id ? "page" : undefined}
            onClick={() => onTab(id)}
            data-testid={`package-rail-${id}`}
            sx={{
                "borderRadius": 1,
                "gap": 1.25,
                "minHeight": 40,
                "flex": {xs: "0 0 auto", md: "initial"},
                "&.Mui-selected": {
                    boxShadow: (theme) => `inset 3px 0 0 ${theme.palette.primary.main}`,
                },
            }}
        >
            <Box
                component="span"
                aria-hidden="true"
                sx={{
                    width: 22,
                    height: 22,
                    flex: "0 0 22px",
                    borderRadius: "50%",
                    border: lead ? 1 : 0,
                    borderColor: "divider",
                    display: {xs: lead ? "inline-flex" : "none", md: "inline-flex"},
                    alignItems: "center",
                    justifyContent: "center",
                    typography: "caption",
                    color: "text.secondary",
                }}
            >
                {lead}
            </Box>
            <Typography
                variant="body2"
                component="span"
                sx={{flex: "1 1 auto", minWidth: 0}}
                noWrap
            >
                {label}
            </Typography>
            {trail}
        </ListItemButton>
    )
    return (
        <Paper
            component="nav"
            variant="outlined"
            aria-label={String(t("configurationPackage.hub.rail.label"))}
            data-testid="package-rail"
            sx={{
                flex: {md: "0 0 248px"},
                // Stretched on phones, so its own horizontal scroll applies instead of
                // the strip widening the page; top-aligned beside the panels on wide screens.
                alignSelf: {xs: "stretch", md: "start"},
                p: 0.75,
                minWidth: 0,
                maxWidth: "100%",
                overflowX: {xs: "auto", md: "visible"},
            }}
        >
            <List
                component="div"
                dense
                disablePadding
                sx={{display: "flex", flexDirection: {xs: "row", md: "column"}, gap: 0.25}}
            >
                {item("overview", String(t("configurationPackage.hub.rail.overview")), null)}
                <ListSubheader
                    component="div"
                    disableSticky
                    sx={{
                        display: {xs: "none", md: "block"},
                        lineHeight: 2.5,
                        typography: "overline",
                        color: "text.secondary",
                    }}
                >
                    {t("configurationPackage.hub.rail.sections")}
                </ListSubheader>
                {sections.map(({section, badge}, index) =>
                    item(
                        section,
                        String(t(`configurationPackage.sections.${section}`)),
                        index + 1,
                        <Box
                            component="span"
                            sx={{display: {xs: "none", md: "inline-flex"}}}
                            title={String(t(`configurationPackage.hub.badge.${badge}`))}
                        >
                            <BadgeDot badge={badge} />
                        </Box>
                    )
                )}
                {projects &&
                    item(
                        PROJECTS_ROW,
                        String(t("configurationPackage.projects.title")),
                        sections.length + 1,
                        <Box
                            component="span"
                            sx={{display: {xs: "none", md: "inline-flex"}}}
                            title={String(t(`configurationPackage.hub.badge.${projects}`))}
                        >
                            <BadgeDot badge={projects} />
                        </Box>
                    )}
                <Divider sx={{my: 0.75, display: {xs: "none", md: "block"}}} />
                {item(
                    "trust",
                    String(t("configurationPackage.hub.rail.trust")),
                    null,
                    trustBlocked ? (
                        <Box component="span" sx={{display: "inline-flex"}}>
                            <BadgeDot badge="blocked" />
                        </Box>
                    ) : undefined
                )}
                {item("history", String(t("configurationPackage.hub.rail.history")), null)}
            </List>
        </Paper>
    )
}

/** A small status mark; the chip next to it, or its title, carries the words. */
const BadgeDot: React.FC<{badge: SectionBadge}> = ({badge}) => {
    const color = BADGE_COLOR[badge]
    return (
        <Box
            component="span"
            aria-hidden="true"
            data-badge={badge}
            sx={{
                width: 10,
                height: 10,
                borderRadius: "50%",
                bgcolor: color === "default" ? "transparent" : `${color as string}.main`,
                border: color === "default" ? 1.5 : 0,
                borderColor: "text.disabled",
            }}
        />
    )
}

const STAGE_MARK: Record<RunStage["state"], string> = {
    done: "✓",
    current: "•",
    running: "…",
    blocked: "!",
    stale: "!",
    attention: "!",
    pending: "",
}

/** Package → Preview → Review → Apply for the run being shown. */
export const RunStages: React.FC<{stages: RunStage[]}> = ({stages}) => {
    const {t} = useTranslation()
    return (
        <Box
            component="ol"
            aria-label={String(t("configurationPackage.hub.stagesLabel"))}
            data-testid="package-run-stages"
            sx={{
                display: "grid",
                gridTemplateColumns: "repeat(4, minmax(0, 1fr))",
                listStyle: "none",
                m: 0,
                p: 0,
                gap: 1,
            }}
        >
            {stages.map(({step, state}) => {
                const tone =
                    state === "done"
                        ? "success.main"
                        : state === "attention"
                          ? "error.main"
                          : state === "blocked" || state === "stale"
                            ? "warning.main"
                            : state === "current" || state === "running"
                              ? "info.main"
                              : "divider"
                return (
                    <Box
                        component="li"
                        key={step}
                        aria-current={
                            state === "current" || state === "running" ? "step" : undefined
                        }
                        data-state={state}
                        sx={{display: "flex", flexDirection: "column", gap: 0.5, minWidth: 0}}
                    >
                        <Box
                            aria-hidden="true"
                            sx={{
                                height: 4,
                                borderRadius: 2,
                                bgcolor: tone,
                            }}
                        />
                        <Typography variant="body2" sx={{fontWeight: 500}} noWrap>
                            {STAGE_MARK[state] ? `${STAGE_MARK[state]} ` : ""}
                            {t(`configurationPackage.hub.stages.${step}`)}
                        </Typography>
                        <Typography variant="caption" color="text.secondary" noWrap>
                            {t(`configurationPackage.hub.stageState.${state}`)}
                        </Typography>
                    </Box>
                )
            })}
        </Box>
    )
}

/** What the platform recorded as applied on this tenant, separate from the run. */
export const TenantReceipt: React.FC<{
    receipt: AppliedReceipt | null | undefined
    /** A later Apply that stopped partway: the tenant is partly updated beyond this receipt. */
    partialTaskId?: string
    onHistory: () => void
}> = ({receipt, partialTaskId, onHistory}) => {
    const {t} = useTranslation()
    const headingId = useId()
    const rows: [string, string, boolean?][] = receipt
        ? [
              [
                  String(t("configurationPackage.hub.receipt.sha")),
                  receipt.packageSha256 ?? "?",
                  true,
              ],
              // The task row's created_at: when the run started, not when it finished.
              [String(t("configurationPackage.hub.historyStarted")), receipt.startedAt],
              ...(receipt.appliedBy
                  ? ([[String(t("configurationPackage.hub.receipt.by")), receipt.appliedBy]] as [
                        string,
                        string,
                    ][])
                  : []),
              [String(t("configurationPackage.hub.receipt.task")), receipt.taskId, true],
          ]
        : []
    return (
        <Paper
            component="section"
            variant="outlined"
            aria-labelledby={headingId}
            data-testid="package-receipt"
            sx={{p: 2, minWidth: 0}}
        >
            <Stack direction="row" sx={{alignItems: "center", justifyContent: "space-between"}}>
                <Typography id={headingId} variant="subtitle2" component="h3">
                    {t("configurationPackage.hub.receipt.title")}
                </Typography>
                <Button size="small" variant="text" onClick={onHistory}>
                    {t("configurationPackage.hub.rail.history")}
                </Button>
            </Stack>
            {partialTaskId && (
                <Typography
                    variant="body2"
                    color="warning.main"
                    data-testid="package-receipt-partial"
                    sx={{mt: 0.5, overflowWrap: "anywhere"}}
                >
                    {t("configurationPackage.hub.recovery.partial", {taskId: partialTaskId})}
                </Typography>
            )}
            {receipt === undefined ? (
                <Typography variant="body2" color="text.secondary">
                    {t("configurationPackage.hub.receipt.loading")}
                </Typography>
            ) : receipt === null ? (
                <Typography variant="body2" color="text.secondary">
                    {t("configurationPackage.hub.receipt.none")}
                </Typography>
            ) : (
                <Box
                    component="dl"
                    sx={{
                        display: "grid",
                        gridTemplateColumns: "max-content minmax(0, 1fr)",
                        columnGap: 2,
                        rowGap: 0.75,
                        m: 0,
                        mt: 1,
                    }}
                >
                    {rows.map(([label, value, mono]) => (
                        <React.Fragment key={label}>
                            <Typography component="dt" variant="body2" color="text.secondary">
                                {label}
                            </Typography>
                            <Typography
                                component="dd"
                                variant="body2"
                                title={value}
                                sx={{
                                    m: 0,
                                    minWidth: 0,
                                    overflow: "hidden",
                                    textOverflow: "ellipsis",
                                    whiteSpace: "nowrap",
                                    fontFamily: mono ? "monospace" : undefined,
                                }}
                            >
                                {value}
                            </Typography>
                        </React.Fragment>
                    ))}
                </Box>
            )}
        </Paper>
    )
}

/** One line summary of the requirements, e.g. "6 of 7 sections required · Census required",
 * and the Projects choice when one is given. */
export const RequirementsSummary: React.FC<{
    requirements: PackageRequirements
    projects?: ProjectsChoice
}> = ({requirements, projects}) => {
    const {t} = useTranslation()
    return (
        <>
            {t("configurationPackage.workflow.optionsSummary", {
                selected: requirements.sections.length,
                available: PACKAGE_SECTIONS.length,
            })}
            {" · "}
            {t(
                requirements.census === "required"
                    ? "configurationPackage.workflow.censusRequired"
                    : "configurationPackage.workflow.censusOptional"
            )}
            {projects && (
                <>
                    {" · "}
                    {t(
                        projects === "import"
                            ? "configurationPackage.projects.summaryImport"
                            : "configurationPackage.projects.summarySkip"
                    )}
                </>
            )}
        </>
    )
}

/**
 * An information button immediately to the right of a control's label: its
 * help shows on hover and on keyboard focus, and a tap or click (Enter or
 * Space too) toggles it, for touch. It sits outside the label, so using it
 * never toggles the checkbox.
 */
export const InfoTip: React.FC<{label: string; help: string; testId?: string}> = ({
    label,
    help,
    testId,
}) => {
    const [open, setOpen] = useState(false)
    return (
        <Tooltip
            title={help}
            open={open}
            onOpen={() => setOpen(true)}
            onClose={() => setOpen(false)}
            describeChild
            enterTouchDelay={0}
            leaveTouchDelay={8000}
            arrow
        >
            <IconButton
                size="small"
                aria-label={label}
                data-testid={testId}
                onClick={(event) => {
                    event.preventDefault()
                    event.stopPropagation()
                    setOpen((shown) => !shown)
                }}
                sx={{p: 0.5, color: "text.secondary"}}
            >
                <InfoOutlinedIcon sx={{fontSize: 18}} />
            </IconButton>
        </Tooltip>
    )
}

/** Short, generic help for each section's row. */
const SECTION_HELP: Record<PackageSection, string> = {
    "tenant-configuration": "configurationPackage.sectionHelp.tenant-configuration",
    "tenant-settings": "configurationPackage.sectionHelp.tenant-settings",
    "role-permissions": "configurationPackage.sectionHelp.role-permissions",
    "admin-accounts": "configurationPackage.sectionHelp.admin-accounts",
    "trustees": "configurationPackage.importChoice.trusteesHelp",
    "message-templates": "configurationPackage.sectionHelp.message-templates",
    "messaging-accounts": "configurationPackage.sectionHelp.messaging-accounts",
    "election-event": "configurationPackage.sectionHelp.election-event",
}

/**
 * The package options as one list: one row per section in apply order, the
 * census right after the election event it comes with, then Projects. Each
 * row has its import checkbox (what the preview and application actually
 * import; a cleared section is reported as skipped) and, separately, a
 * compact Required checkbox (what the package must carry, a strictness
 * check). Projects is a choice only: an absent schedule is never a blocker.
 * The census follows the election event (the signed event is imported
 * whole); messaging accounts and Projects need the event.
 */
export const PackageOptions: React.FC<{
    selection: ImportSelection
    onToggleImport: (section: PackageSection) => void
    requirements: PackageRequirements
    onToggleRequirement: (section: PackageSection) => void
    onCensus: (census: PackageRequirements["census"]) => void
    projects: ProjectsChoice
    /** The operator already manages Projects; the import never grants it. */
    projectsPermitted: boolean
    onToggleProjects: () => void
    disabled?: boolean
    testId?: string
}> = ({
    selection,
    onToggleImport,
    requirements,
    onToggleRequirement,
    onCensus,
    projects,
    projectsPermitted,
    onToggleProjects,
    disabled,
    testId,
}) => {
    const {t} = useTranslation()
    const headingId = useId()
    const requiredId = useId()
    const withEvent = selection.includes("election-event")
    const row = (
        key: string,
        importControl: React.ReactNode,
        help: string,
        label: string,
        required: React.ReactNode
    ) => (
        <Box
            key={key}
            data-testid={`package-option-${key}`}
            sx={{
                display: "flex",
                alignItems: "center",
                gap: 1,
                minHeight: 40,
                borderBottom: 1,
                borderColor: "divider",
            }}
        >
            <Box sx={{display: "flex", alignItems: "center", flex: "1 1 auto", minWidth: 0}}>
                {importControl}
                <InfoTip
                    label={String(t("configurationPackage.options.about", {item: label}))}
                    help={help}
                    testId={`package-option-help-${key}`}
                />
            </Box>
            <Box sx={{flex: "0 0 96px", display: "flex", justifyContent: "center"}}>
                {required}
            </Box>
        </Box>
    )
    const requiredBox = (checked: boolean, name: string, onChange: (checked: boolean) => void) => (
        <Checkbox
            size="small"
            checked={checked}
            disabled={disabled}
            onChange={(event) => onChange(event.target.checked)}
            inputProps={{"aria-label": name, "aria-describedby": requiredId}}
        />
    )
    const sectionRow = (section: PackageSection) => {
        const label = String(t(`configurationPackage.sections.${section}`))
        const blocked = NEEDS_EVENT.includes(section) && !withEvent
        return row(
            section,
            <FormControlLabel
                disabled={disabled || blocked}
                sx={{mr: 0}}
                control={
                    <Checkbox
                        checked={selection.includes(section)}
                        onChange={() => onToggleImport(section)}
                        inputProps={{"aria-label": `import ${section}`}}
                    />
                }
                label={label}
            />,
            String(t(SECTION_HELP[section])),
            label,
            requiredBox(requirements.sections.includes(section), section, () =>
                onToggleRequirement(section)
            )
        )
    }
    const censusLabel = String(t("configurationPackage.importChoice.census"))
    // The census is imported with the signed event, never alone; requiring it is separate.
    const censusRow = row(
        "census",
        <FormControlLabel
            disabled
            sx={{mr: 0}}
            control={<Checkbox checked={withEvent} inputProps={{"aria-label": "import census"}} />}
            label={censusLabel}
        />,
        String(t("configurationPackage.importChoice.censusHelp")),
        censusLabel,
        requiredBox(requirements.census === "required", "census", (checked) =>
            onCensus(checked ? "required" : "optional")
        )
    )
    const projectsLabel = String(t("configurationPackage.projects.title"))
    return (
        <Box
            role="group"
            aria-labelledby={headingId}
            data-testid={testId ?? "package-import-picker"}
            sx={{display: "grid", mb: 1.5}}
        >
            <Typography id={headingId} variant="subtitle1" component="h4">
                {t("configurationPackage.options.title")}
            </Typography>
            <Typography variant="body2" color="text.secondary" sx={{mb: 0.5}}>
                {t("configurationPackage.options.help")}
            </Typography>
            <Box
                aria-hidden="true"
                sx={{
                    display: "flex",
                    gap: 1,
                    borderBottom: 1,
                    borderColor: "divider",
                    typography: "overline",
                    color: "text.secondary",
                    lineHeight: 2,
                }}
            >
                <Box sx={{flex: "1 1 auto"}}>{t("configurationPackage.options.import")}</Box>
                <Box sx={{flex: "0 0 96px", textAlign: "center"}}>
                    {t("configurationPackage.options.required")}
                </Box>
            </Box>
            <Box sx={{display: "flex", alignItems: "center", justifyContent: "flex-end"}}>
                <Typography
                    id={requiredId}
                    variant="caption"
                    color="text.secondary"
                    sx={{flex: "1 1 auto"}}
                >
                    {t("configurationPackage.options.requiredMeans")}
                </Typography>
                <InfoTip
                    label={String(
                        t("configurationPackage.options.about", {
                            item: t("configurationPackage.options.required"),
                        })
                    )}
                    help={String(t("configurationPackage.hub.requirementsHelp"))}
                    testId="package-option-help-required"
                />
            </Box>
            {PACKAGE_SECTIONS.flatMap((section) =>
                section === "election-event"
                    ? [sectionRow(section), censusRow]
                    : [sectionRow(section)]
            )}
            {row(
                "projects",
                <FormControlLabel
                    disabled={disabled || !projectsPermitted || !withEvent}
                    sx={{mr: 0}}
                    control={
                        <Checkbox
                            checked={projectsPermitted && withEvent && projects === "import"}
                            onChange={onToggleProjects}
                            inputProps={{"aria-label": "projects"}}
                        />
                    }
                    label={projectsLabel}
                />,
                String(t("configurationPackage.projects.help")),
                projectsLabel,
                // A choice, never a requirement: an absent schedule is not a blocker.
                <Typography variant="caption" color="text.secondary">
                    {t("configurationPackage.options.neverRequired")}
                </Typography>
            )}
            {/* Why a control is disabled: said once, not as per-row help. */}
            {!withEvent && (
                <Typography variant="caption" color="text.secondary" sx={{mt: 0.5}}>
                    {t("configurationPackage.importChoice.needsEvent")}
                </Typography>
            )}
            {!projectsPermitted && (
                <Typography variant="caption" color="text.secondary" sx={{mt: 0.5}}>
                    {t("configurationPackage.projects.notPermitted")}
                </Typography>
            )}
        </Box>
    )
}

/** One line: how many sections are imported and which are skipped. */
export const ImportSummary: React.FC<{selection: ImportSelection | undefined}> = ({selection}) => {
    const {t} = useTranslation()
    if (!selection) return <>{t("configurationPackage.importChoice.summaryAll")}</>
    const skipped = PACKAGE_SECTIONS.filter((section) => !selection.includes(section))
    return (
        <>
            {t("configurationPackage.importChoice.summary", {
                selected: selection.length,
                available: PACKAGE_SECTIONS.length,
            })}
            {skipped.length > 0 && (
                <>
                    {" · "}
                    {t("configurationPackage.importChoice.summarySkipped", {
                        sections: skipped
                            .map((section) => t(`configurationPackage.sections.${section}`))
                            .join(", "),
                    })}
                </>
            )}
        </>
    )
}

/** What the run did, or would do, to Projects: honest about what is not known. */
export const ProjectsResult: React.FC<{projects: ProjectsView; testId?: string}> = ({
    projects,
    testId,
}) => {
    const {t} = useTranslation()
    const counts = projects.counts
    const zoneSource = projects.timezoneSource
        ? ` (${t(`configurationPackage.projects.timezoneSource.${projects.timezoneSource}`)})`
        : ""
    // Uncertain/pending states use text.primary: warning.main is below 4.5:1 for normal-size
    // text. The state wording itself carries the warning.
    const severity =
        projects.state === "blocked" || projects.state === "failed" ? "error.main" : "text.primary"
    return (
        <Box data-testid={testId ?? "package-projects-result"} data-state={projects.state}>
            <Typography variant="body2" sx={{fontWeight: 500, color: severity}}>
                {t("configurationPackage.projects.title")}
                {": "}
                {t(`configurationPackage.projects.state.${projects.state}`, {
                    defaultValue: projects.state,
                })}
            </Typography>
            {projects.name && (
                <Typography variant="body2">
                    {t(
                        projects.projectExists === false
                            ? "configurationPackage.projects.newProject"
                            : "configurationPackage.projects.existingProject",
                        {name: projects.name}
                    )}
                </Typography>
            )}
            {counts && (
                <Typography variant="body2" data-testid="package-projects-counts">
                    {t("configurationPackage.projects.counts", {
                        create: counts.create,
                        update: counts.update,
                        unchanged: counts.unchanged,
                        delete: counts.delete,
                        kept: counts.kept,
                    })}
                </Typography>
            )}
            {projects.enablesPlugin && (
                <Typography variant="body2">
                    {t(
                        projects.state === "applied"
                            ? "configurationPackage.projects.enabled"
                            : "configurationPackage.projects.willEnable"
                    )}
                </Typography>
            )}
            {projects.projectTimezone && (
                <Typography variant="body2" data-testid="package-projects-timezone-resolved">
                    {t("configurationPackage.projects.projectTimezone", {
                        zone: projects.projectTimezone,
                    })}
                    {zoneSource}
                </Typography>
            )}
            {projects.reason && (
                <Typography variant="body2">{safeText(projects.reason)}</Typography>
            )}
            {projects.errors.map((error, index) => (
                <Typography key={index} variant="body2" color="text.secondary">
                    {safeText(error)}
                </Typography>
            ))}
        </Box>
    )
}

/** Upload → Preview → Review → Apply, with the current step marked. */
export const WizardSteps: React.FC<{current: number}> = ({current}) => {
    const {t} = useTranslation()
    const steps = ["package", "preview", "review", "apply"] as const
    return (
        <Box
            component="ol"
            aria-label={String(t("configurationPackage.hub.stagesLabel"))}
            data-testid="package-wizard-steps"
            sx={{display: "flex", flexWrap: "wrap", gap: 2, listStyle: "none", m: 0, p: 0}}
        >
            {steps.map((step, index) => (
                <Box
                    component="li"
                    key={step}
                    aria-current={index === current ? "step" : undefined}
                    sx={{
                        display: "flex",
                        alignItems: "center",
                        gap: 0.75,
                        typography: "body2",
                        fontWeight: index === current ? 500 : 400,
                        color: index === current ? "text.primary" : "text.secondary",
                    }}
                >
                    <Box
                        component="span"
                        aria-hidden="true"
                        sx={{
                            width: 22,
                            height: 22,
                            borderRadius: "50%",
                            border: 1,
                            borderColor: index === current ? "primary.main" : "divider",
                            bgcolor: index === current ? "primary.main" : "transparent",
                            color: index === current ? "primary.contrastText" : "text.secondary",
                            display: "inline-flex",
                            alignItems: "center",
                            justifyContent: "center",
                            typography: "caption",
                        }}
                    >
                        {index < current ? "✓" : index + 1}
                    </Box>
                    {t(`configurationPackage.hub.stages.${step}`)}
                </Box>
            ))}
        </Box>
    )
}
