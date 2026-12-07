// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useMemo, useState} from "react"
import {useTranslation} from "react-i18next"
import {
    Identifier,
    useDataProvider,
    useGetList,
    useGetOne,
    useNotify,
    useRefresh,
} from "react-admin"
import {Link as RouterLink} from "react-router-dom"
import {useMutation, useQuery} from "@apollo/client"
import {useQuery as useLookup} from "@tanstack/react-query"
import {
    Accordion,
    AccordionDetails,
    AccordionSummary,
    Box,
    Button,
    Checkbox,
    CircularProgress,
    FormControlLabel,
    IconButton,
    Link,
    Radio,
    TextField,
    Tooltip,
} from "@mui/material"
import {styled} from "@mui/material/styles"
import ArrowBackIosNewIcon from "@mui/icons-material/ArrowBackIosNew"
import ArrowForwardIosIcon from "@mui/icons-material/ArrowForwardIos"
import CheckIcon from "@mui/icons-material/Check"
import CloseIcon from "@mui/icons-material/Close"
import ContentCopyIcon from "@mui/icons-material/ContentCopy"
import ExpandMoreIcon from "@mui/icons-material/ExpandMore"
import InfoOutlinedIcon from "@mui/icons-material/InfoOutlined"
import WarningAmberIcon from "@mui/icons-material/WarningAmber"
import {Dialog} from "@sequentech/ui-essentials"
import {
    ChangeApplicationStatusMutation,
    GetUserProfileAttributesQuery,
    Sequent_Backend_Applications,
    Sequent_Backend_Election_Event,
} from "@/gql/graphql"
import {useSignedAction} from "@/hooks/useSignedAction"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {CHANGE_APPLICATION_STATUS} from "@/queries/ChangeApplicationStatus"
import {USER_PROFILE_ATTRIBUTES} from "@/queries/GetUserProfileAttributes"
import {getAttributeLabel} from "@/services/UserService"
import {ApplicationsError, IApplicationsStatus, RejectReason} from "@/types/applications"
import {IPermissions} from "@/types/keycloak"
import {voterLinkTarget} from "../User/voterLink"
import {useLogsPermissions} from "../ElectionEvent/useLogsPermissions"
import {ILogRow} from "@/components/logs/LogEntryDialog"
import {LOGS_TAB_ID} from "@/components/logs/messagingLogFilters"
import {ApprovalRecordedComparison} from "./ApprovalRecordedComparison"
import {ApprovalStatusChip} from "./ApprovalChips"
import {ApprovalVoterStep, NO_VOTER} from "./ApprovalVoterStep"
import {convertToCamelCase} from "./UtilsApprovals"
import {useSupportReference} from "./useSupportReference"
import {
    EIdentityMethod,
    conditionLabels,
    profileFieldLabel,
    rejectionReasonKey,
} from "./approvalMatrix"
import {
    ERegistryChange,
    ICandidate,
    IRegistryVoter,
    VoterFilter,
    applicantData,
    applicantName,
    candidateFilters,
    closestCandidates,
    decidedBy,
    decisionDetails,
    differenceText,
    differingFields,
    displayValue,
    enrolledAttributes,
    enrolledVoterId,
    initials,
    joinList,
    listAnnotation,
    rankCandidates,
    recordedOutcome,
    searchFilters,
    sentToPersonByPolicy,
    voterEdit,
    voterName,
    voterNameAndUsername,
    waitingTime,
} from "./approvalReview"
import {
    Avatar,
    Muted,
    Notice,
    NoticeTitle,
    NumberBadge,
    OptionCard,
    OptionTitle,
    Overline,
    Tag,
    TagRow,
} from "./approvalStyles"

/** How many registry voters each lookup asks for. */
const LOOKUP_SIZE = 10
/** How many registry voters the step offers. */
const CANDIDATES_SHOWN = 5
/** The audit log entries searched for the edit of a registry voter. */
const EDIT_LOG_SIZE = 100
const KEYCLOAK_ADMIN_EVENT = "KeycloakAdminEvent"
const MIDDLE_NAME = "middleName"

/** The Logs tab showing the identity provider's administration events, where voter edits are. */
const voterEditsLogTarget = (electionEventId: string) => ({
    pathname: `/sequent_backend_election_event/${electionEventId}`,
    search: `?${new URLSearchParams({
        tabId: LOGS_TAB_ID,
        filter: JSON.stringify({statement_kind: KEYCLOAK_ADMIN_EVENT}),
        displayedFilters: JSON.stringify({statement_kind: true}),
    }).toString()}`,
})

const STEPS = ["identity", "voter", "decide"] as const
type Step = (typeof STEPS)[number]

const STEP_LINE = "1px dashed #8A90A0"
/** The width from which the steps fit on one line with their labels beside their numbers. */
const STEPS_INLINE = "@container review-steps (min-width: 720px)"

/** Measures the width the steps have, which is narrower than the window beside the side menu. */
const StepperFrame = styled("div")({
    containerType: "inline-size",
    containerName: "review-steps",
    margin: "24px 0 16px",
})

/**
 * The review's steps across the whole width, in three equal thirds: the first at the left, the
 * second centered and the last at the right. Each step puts its label under its number, over one
 * line behind the numbers. With room for it, labels sit beside their numbers and lines join the
 * steps (the outer columns stay equal, so the second step stays centered).
 */
const Stepper = styled("ol")({
    "position": "relative",
    "display": "grid",
    "gridTemplateColumns": "repeat(3, minmax(0, 1fr))",
    "alignItems": "start",
    "columnGap": "8px",
    "margin": 0,
    "padding": 0,
    "listStyle": "none",
    "&::before": {
        content: '""',
        position: "absolute",
        top: "12px",
        left: "12px",
        right: "12px",
        borderTop: STEP_LINE,
    },
    [STEPS_INLINE]: {
        "gridTemplateColumns": "minmax(0, 1fr) auto minmax(0, 1fr)",
        "alignItems": "center",
        "columnGap": "12px",
        "&::before": {display: "none"},
    },
})

const StepItem = styled("li")({
    "position": "relative",
    "display": "flex",
    "flexDirection": "column",
    "alignItems": "center",
    "gap": "4px",
    "minWidth": 0,
    "fontSize": "13px",
    "lineHeight": "18px",
    "textAlign": "center",
    // A word longer than its third, in some languages, breaks rather than overlapping a step.
    "overflowWrap": "anywhere",
    "color": "#5B6272",
    "&[aria-current='step'], &[data-done='true']": {color: "#191D23"},
    "&:first-of-type": {alignItems: "flex-start", textAlign: "left"},
    "&:last-of-type": {alignItems: "flex-end", textAlign: "right"},
    [STEPS_INLINE]: {
        "flexDirection": "row",
        "alignItems": "center",
        "gap": "8px",
        "fontSize": "15px",
        "lineHeight": "22px",
        "textAlign": "left",
        "overflowWrap": "normal",
        "&:first-of-type": {alignItems: "center", textAlign: "left"},
        "&:last-of-type": {alignItems: "center", justifyContent: "flex-end"},
        "&:first-of-type::after, &:last-of-type::before": {
            content: '""',
            flex: "1 1 auto",
            minWidth: "16px",
            borderTop: STEP_LINE,
            margin: "0 4px",
        },
    },
})

const Section = styled(Accordion)({
    "width": "100%",
    "margin": "0 0 8px !important",
    "boxShadow": "0 1px 2px rgba(15, 5, 76, 0.12)",
    "&::before": {display: "none"},
})

const DetailsTable = styled("table")({
    "width": "100%",
    "borderCollapse": "collapse",
    "border": "1px solid #E3E7EF",
    "fontSize": "14px",
    "& th, & td": {
        padding: "8px 16px",
        borderBottom: "1px solid #E3E7EF",
        textAlign: "left",
    },
    "& th": {width: "40%", fontWeight: 600},
})

const Footer = styled("div")(({theme}) => ({
    position: "sticky",
    bottom: 0,
    zIndex: 2,
    display: "flex",
    flexWrap: "wrap",
    justifyContent: "space-between",
    gap: "12px",
    marginTop: "32px",
    padding: "16px",
    background: theme.palette.white,
    boxShadow: "0 -2px 6px rgba(15, 5, 76, 0.08)",
}))

/** The voter an approved enrollment admitted, linked to the Voters tab filtered to them. */
const AdmittedVoterLink: React.FC<{electionEventId: string; voterId: string}> = ({
    electionEventId,
    voterId,
}) => {
    const {t} = useTranslation()
    const [tenantId] = useTenantStore()
    const authContext = useContext(AuthContext)
    // No election alias: refused for Post-limited users (meta#15728).
    const isPostLimited = authContext.permissionLabels.length > 0
    const {data} = useGetList<IRegistryVoter & {id: string}>(
        "user",
        {
            filter: {tenant_id: tenantId, election_event_id: electionEventId, user_ids: [voterId]},
            pagination: {page: 1, perPage: 1},
            sort: {field: "id", order: "ASC"},
        },
        {enabled: !isPostLimited}
    )
    const voter = data?.find((candidate) => candidate.id === voterId)
    if (!voter?.username) {
        return null
    }
    return (
        <Box sx={{marginTop: "12px"}}>
            <Overline sx={{margin: "0 0 4px"}}>
                {t("approvalsScreen.review.enrolledVoter")}
            </Overline>
            <Link
                component={RouterLink}
                to={voterLinkTarget(electionEventId, voter.username)}
                title={String(t("approvalsScreen.review.openVoter"))}
                color="inherit"
                sx={{fontWeight: 600}}
            >
                {voterNameAndUsername(voter)}
            </Link>
        </Box>
    )
}

export interface ViewApprovalProps {
    electionEventId: string
    electionId?: string
    currApprovalId: Identifier | String | null
    goBack: () => void
    /** Opens the approval matrix with the example of this enrollment's recorded decision. */
    onViewRule?: (application: Sequent_Backend_Applications) => void
    electionEventRecord?: Sequent_Backend_Election_Event
}

export const ViewApproval: React.FC<ViewApprovalProps> = ({
    electionEventId,
    currApprovalId,
    goBack,
    onViewRule,
}) => {
    const {t, i18n} = useTranslation()
    const [tenantId] = useTenantStore()
    const authContext = useContext(AuthContext)
    const notify = useNotify()
    const refresh = useRefresh()
    const dataProvider = useDataProvider()
    const openSigning = useSignedAction()
    const supportReference = useSupportReference(currApprovalId ? String(currApprovalId) : null)

    const [step, setStep] = useState<Step | null>("identity")
    const [faceToFace, setFaceToFace] = useState(false)
    const [chosen, setChosen] = useState<string | null>(null)
    const [search, setSearch] = useState("")
    const [lookedUp, setLookedUp] = useState("")
    const [verdict, setVerdict] = useState<"approve" | "reject" | null>(null)
    const [reason, setReason] = useState<RejectReason>(RejectReason.NO_VOTER)
    const [message, setMessage] = useState("")
    const [confirmApprove, setConfirmApprove] = useState(false)
    const [sending, setSending] = useState(false)
    const [copied, setCopied] = useState(false)
    const now = useMemo(() => new Date(), [])

    const {data: userAttributes} = useQuery<GetUserProfileAttributesQuery>(
        USER_PROFILE_ATTRIBUTES,
        {variables: {tenantId, electionEventId}}
    )
    const {
        data: task,
        isLoading,
        error,
    } = useGetOne<Sequent_Backend_Applications>("sequent_backend_applications", {
        id: currApprovalId,
    })
    const [changeStatus] = useMutation<ChangeApplicationStatusMutation>(CHANGE_APPLICATION_STATUS)

    // The registry is searched a moment after the administrator stops typing.
    useEffect(() => {
        const timer = setTimeout(() => setLookedUp(search.trim()), 400)
        return () => clearTimeout(timer)
    }, [search])

    const profileAttributes = userAttributes?.get_user_profile_attributes
    const fieldLabel = useMemo(
        () => profileFieldLabel(profileAttributes ?? [], t, getAttributeLabel),
        [profileAttributes, t]
    )
    const decision = useMemo(() => (task ? decisionDetails(task) : null), [task])
    const comparedFields = useMemo(() => {
        const decided = Object.keys(decision?.fields ?? {})
        const asked = task ? listAnnotation(task, "search-attributes") : []
        // The decision lists the fields in alphabetical order; keep the order asked for.
        return decided.length > 0
            ? [
                  ...asked.filter((field) => decided.includes(field)),
                  ...decided.filter((field) => !asked.includes(field)),
              ]
            : asked
    }, [decision, task])
    const unsetAttributes = useMemo(
        () => (task ? listAnnotation(task, "unset-attributes") : []),
        [task]
    )
    const status = String(task?.status ?? "").toUpperCase()
    const isAccepted = status === IApplicationsStatus.ACCEPTED

    // The registry is searched as the enrollment flow searches it: the whole election event's
    // enabled voters, not one election's.
    const findVoters = async (filters: VoterFilter[]): Promise<IRegistryVoter[]> => {
        // The event-wide lookup has no election alias: refused for Post-limited users.
        if (authContext.permissionLabels.length > 0) {
            return []
        }
        const pages = await Promise.all(
            filters.map((filter) =>
                dataProvider.getList<IRegistryVoter & {id: string}>("user", {
                    filter: {
                        tenant_id: tenantId,
                        election_event_id: electionEventId,
                        enabled: true,
                        ...filter,
                    },
                    pagination: {page: 1, perPage: LOOKUP_SIZE},
                    sort: {field: "id", order: "ASC"},
                })
            )
        )
        return pages.flatMap((page) => page.data)
    }
    const closestFilters: VoterFilter[] = useMemo(
        () => (task ? candidateFilters(task, comparedFields) : []),
        [task, comparedFields]
    )
    const searchedFilters: VoterFilter[] = useMemo(
        () => (lookedUp ? searchFilters(lookedUp) : []),
        [lookedUp]
    )
    const closestLookup = useLookup({
        queryKey: ["approval-candidates", electionEventId, currApprovalId, closestFilters],
        enabled: !!task && !isAccepted && closestFilters.length > 0,
        queryFn: () => findVoters(closestFilters),
    })
    const searchLookup = useLookup({
        queryKey: ["approval-search", electionEventId, currApprovalId, searchedFilters],
        enabled: !!task && !isAccepted && searchedFilters.length > 0,
        queryFn: () => findVoters(searchedFilters),
    })
    const lookup = lookedUp ? searchLookup : closestLookup
    const rank = (voters: IRegistryVoter[] | undefined): ICandidate[] =>
        task
            ? rankCandidates(task, voters ?? [], comparedFields, unsetAttributes).slice(
                  0,
                  CANDIDATES_SHOWN
              )
            : []
    // What the registry says now, against what the rules saw when they decided: every
    // voter the lookup returned is compared before the list is cut to the few shown.
    const closestCompared = useMemo(
        () =>
            task
                ? closestCandidates(
                      task,
                      decision,
                      closestLookup.data ?? [],
                      comparedFields,
                      unsetAttributes,
                      CANDIDATES_SHOWN
                  )
                : null,
        [task, decision, closestLookup.data, comparedFields, unsetAttributes]
    )
    const closest = closestCompared?.shown ?? []
    const candidates = useMemo(
        () => (lookedUp ? rank(searchLookup.data) : closest),
        [lookedUp, searchLookup.data, closest]
    )
    const change = closestLookup.isSuccess ? (closestCompared?.change ?? null) : null
    const changedVoterId = change?.voter?.id ?? ""
    const {canReadLogs} = useLogsPermissions()
    const {data: editLog} = useGetList<ILogRow>(
        "electoral_log",
        {
            filter: {election_event_id: electionEventId, statement_kind: KEYCLOAK_ADMIN_EVENT},
            pagination: {page: 1, perPage: EDIT_LOG_SIZE},
            sort: {field: "id", order: "DESC"},
        },
        {enabled: canReadLogs && !!changedVoterId}
    )
    // The rules decided when the enrollment was sent; only a later, exact edit names who.
    const edit = changedVoterId ? voterEdit(editLog ?? [], changedVoterId, task?.created_at) : null
    // The approved enrollments of the voters found: one makes a voter enrolled.
    const candidateIds = candidates.map((candidate) => candidate.voter.id ?? "").filter((id) => id)
    const {data: acceptedApplications} = useGetList<Sequent_Backend_Applications>(
        "sequent_backend_applications",
        {
            filter: {
                tenant_id: tenantId,
                election_event_id: electionEventId,
                applicant_id: candidateIds,
                status: IApplicationsStatus.ACCEPTED,
            },
            pagination: {page: 1, perPage: CANDIDATES_SHOWN * 2},
            sort: {field: "updated_at", order: "DESC"},
        },
        {enabled: !isAccepted && candidateIds.length > 0}
    )

    if (isLoading) {
        return <CircularProgress aria-label={String(t("approvalsScreen.list.title"))} />
    }

    const backButton = (
        <Button variant="secondary" onClick={goBack} startIcon={<ArrowBackIosNewIcon />}>
            {t("approvalsScreen.flow.backToList")}
        </Button>
    )

    if (error || !task) {
        return (
            <Box sx={{padding: "24px 16px"}}>
                <Notice data-tone="error" role="alert" sx={{marginBottom: "16px"}}>
                    {t("approvalsScreen.review.loadError")}
                </Notice>
                {backButton}
            </Box>
        )
    }

    const data = applicantData(task)
    const name = applicantName(task) || String(t("approvalsScreen.list.unnamed"))
    const isPending = status === IApplicationsStatus.PENDING
    const canDecide = !isAccepted
    const identity = decision?.identity ?? null
    const typedByHand = identity === EIdentityMethod.MANUAL_ENTRY
    const chosenCandidate = candidates.find((candidate) => candidate.voter.id === chosen)
    const best = candidates.find((candidate) => !candidate.alreadyEnrolled)
    const officer = decidedBy(task)
    const canOpenVoters =
        authContext.isAuthorized(true, tenantId, IPermissions.ELECTION_EVENT_VOTERS_TAB) &&
        authContext.isAuthorized(true, tenantId, IPermissions.VOTER_READ)
    const admittedVoterId = enrolledVoterId(task)
    const formatDate = (value: string | null | undefined, withTime = true) =>
        value
            ? new Date(value).toLocaleString(i18n.language, {
                  dateStyle: "medium",
                  ...(withTime ? {timeStyle: "short"} : {}),
              })
            : "-"

    const whyApproveIsOff = !chosenCandidate
        ? chosen === NO_VOTER
            ? t("approvalsScreen.flow.decide.noVoter")
            : t("approvalsScreen.flow.decide.chooseVoter")
        : chosenCandidate.alreadyEnrolled
          ? t("approvalsScreen.flow.decide.enrolled")
          : typedByHand && !faceToFace
            ? t("approvalsScreen.flow.decide.faceToFace")
            : null
    const canApprove = whyApproveIsOff === null
    // Approving is offered first; rejecting only once no voter was found.
    const effectiveVerdict =
        verdict ?? (canApprove ? "approve" : isPending && chosen === NO_VOTER ? "reject" : null)
    const messageMissing = reason === RejectReason.OTHER && !message.trim()

    const outcome = recordedOutcome(task)
    const policyOverride = sentToPersonByPolicy(task)
    const ruleText = decision
        ? [
              decision.rule === null
                  ? t("approvalsScreen.review.ruleLast", {version: decision.matrixVersion})
                  : t("approvalsScreen.review.rule", {
                        rule: decision.rule,
                        version: decision.matrixVersion,
                    }),
              outcome?.decision ? t(`approvalsScreen.matrix.decisions.${outcome.decision}`) : "",
          ]
              .filter((part) => part)
              .join(" · ")
        : ""
    const acceptedOf = (voterId: string) =>
        (acceptedApplications ?? []).find((application) => application.applicant_id === voterId)
    /** Why a registry voter counts as enrolled: the attributes enrolling sets, or an approval. */
    const enrolledBecause = (candidate: ICandidate): string => {
        const attributes = enrolledAttributes(candidate.voter, unsetAttributes)
        const accepted = acceptedOf(candidate.voter.id ?? "")
        return [
            attributes.length > 0
                ? t("approvalsScreen.review.enrolledBy.attributes", {
                      count: attributes.length,
                      attributes: joinList(attributes.map(fieldLabel), t),
                  })
                : "",
            accepted
                ? t("approvalsScreen.review.enrolledBy.application", {
                      date: formatDate(accepted.updated_at ?? accepted.created_at, false),
                  })
                : "",
        ]
            .filter((part) => part)
            .join("; ")
    }
    const changedVoter = change?.voter ?? null
    const changedNowEnrolled = closestCompared?.changedNowEnrolled ?? false
    const changeText = change
        ? t(`approvalsScreen.review.registryChanged.${change.change}`, {
              voter: changedVoter ? voterNameAndUsername(changedVoter) : "",
              context: changedVoter ? undefined : "unknown",
          }) +
          (change.change === ERegistryChange.NOW_MATCHES && changedNowEnrolled
              ? ` ${t("approvalsScreen.review.registryChanged.nowEnrolled")}`
              : "")
        : ""
    const editSeconds = edit?.statement_timestamp ?? edit?.created ?? null

    const why = (): string => {
        const rejectionReason = String(
            t(rejectionReasonKey((task.annotations ?? {}).rejection_reason))
        ).toLowerCase()
        if (isAccepted) {
            return officer
                ? t("approvalsScreen.review.why.approvedBy", {
                      name: officer,
                      date: formatDate(task.updated_at, false),
                  })
                : t("approvalsScreen.review.why.approvedAuto")
        }
        if (status === IApplicationsStatus.REJECTED) {
            return officer
                ? t("approvalsScreen.review.why.rejectedBy", {
                      name: officer,
                      date: formatDate(task.updated_at, false),
                      reason: rejectionReason,
                  })
                : t("approvalsScreen.review.why.rejectedAuto", {reason: rejectionReason})
        }
        if (!decision) {
            return t("approvalsScreen.review.why.unknown")
        }
        // The rules rejected it; the event's policy sent it to a person instead.
        // Only a recorded NO_VOTER rejection under a stored PENDING_APPROVAL policy.
        if (policyOverride) {
            return t("approvalsScreen.review.why.policyNoVoter")
        }
        if (typedByHand) {
            return t("approvalsScreen.review.why.typedByHand")
        }
        if (decision.approvedVoters > 1) {
            return t("approvalsScreen.review.why.severalVoters")
        }
        if (!decision.voterFound) {
            return outcome?.decision === IApplicationsStatus.PENDING
                ? `${t("approvalsScreen.review.why.noVoter")} ${t("approvalsScreen.review.why.pending")}`
                : t("approvalsScreen.review.why.noVoter")
        }
        const differing = differingFields(decision)
        if (differing.length === 0) {
            return t("approvalsScreen.review.why.pending")
        }
        // The registry values are those of the closest voter, when it differs in the same details.
        const differences = (best?.details ?? []).filter((detail) => !detail.same)
        const sameDetails =
            differences.length > 0 &&
            differences
                .flatMap((detail) => detail.fields)
                .every((field) => differing.includes(field))
        return sameDetails
            ? t("approvalsScreen.review.why.differs", {
                  count: differences.length,
                  details: differences
                      .map((detail) => differenceText(detail, t, fieldLabel))
                      .join("; "),
              })
            : t("approvalsScreen.review.why.differsFields", {
                  count: differing.length,
                  fields: joinList(
                      differing.map((field) => fieldLabel(field).toLowerCase()),
                      t
                  ),
              })
    }

    const approve = async () => {
        setConfirmApprove(false)
        if (!chosenCandidate) {
            return
        }
        setSending(true)
        try {
            const {data: reply, errors} = await changeStatus({
                variables: {
                    tenant_id: tenantId,
                    id: task.id,
                    user_id: chosenCandidate.voter.id,
                    area_id: task.area_id,
                    election_event_id: electionEventId,
                },
            })
            if (reply?.ApplicationChangeStatus?.error || errors) {
                notify(
                    reply?.ApplicationChangeStatus?.error === ApplicationsError.APPROVED_VOTER
                        ? t("approvalsScreen.notifications.VoterApprovedAlready")
                        : t("approvalsScreen.notifications.approveError"),
                    {type: "error"}
                )
                return
            }
            // Approving a voter may wait for signatures: its panel opens instead.
            if (!openSigning(reply?.ApplicationChangeStatus, {onChange: () => refresh()})) {
                notify(t("approvalsScreen.notifications.approveSuccess", {name}), {
                    type: "success",
                })
            }
            goBack()
        } catch {
            notify(t("approvalsScreen.notifications.approveError"), {type: "error"})
        } finally {
            setSending(false)
        }
    }

    const reject = async () => {
        setSending(true)
        try {
            const {data: reply, errors} = await changeStatus({
                variables: {
                    tenant_id: tenantId,
                    id: task.id,
                    user_id: "",
                    area_id: task.area_id,
                    election_event_id: electionEventId,
                    rejection_reason: reason,
                    rejection_message: reason === RejectReason.OTHER ? message.trim() : undefined,
                },
            })
            if (reply?.ApplicationChangeStatus?.error || errors) {
                notify(t("approvalsScreen.notifications.rejectError"), {type: "error"})
                return
            }
            // Rejecting is the same protected action as approving: it may wait for signatures.
            if (!openSigning(reply?.ApplicationChangeStatus, {onChange: () => refresh()})) {
                notify(t("approvalsScreen.notifications.rejectSuccess", {name}), {type: "success"})
            }
            goBack()
        } catch {
            notify(t("approvalsScreen.notifications.rejectError"), {type: "error"})
        } finally {
            setSending(false)
        }
    }

    const copyId = async () => {
        try {
            await navigator.clipboard.writeText(String(task.id))
            setCopied(true)
        } catch {
            setCopied(false)
        }
    }

    const done = (candidate: Step): boolean =>
        step !== null && STEPS.indexOf(candidate) < STEPS.indexOf(step)

    const section = (key: Step, summary: string, children: React.ReactNode) => {
        const number = STEPS.indexOf(key) + 1
        return (
            <Section
                key={key}
                expanded={step === key}
                onChange={(_, expanded) => setStep(expanded ? key : null)}
                disableGutters
            >
                <AccordionSummary
                    expandIcon={<ExpandMoreIcon />}
                    id={`approval-step-${key}`}
                    aria-controls={`approval-step-${key}-content`}
                >
                    <Box sx={{display: "flex", alignItems: "center", gap: "12px", flexGrow: 1}}>
                        <NumberBadge data-pending={step !== key && !done(key)}>
                            {done(key) ? <CheckIcon fontSize="small" /> : number}
                        </NumberBadge>
                        <Box component="h3" sx={{margin: 0, fontSize: "20px", fontWeight: 600}}>
                            {t(`approvalsScreen.flow.steps.${key}`)}
                        </Box>
                    </Box>
                    {step !== key && summary && (
                        <Box sx={{alignSelf: "center", marginRight: "12px"}}>
                            <Muted>{summary}</Muted>
                        </Box>
                    )}
                </AccordionSummary>
                <AccordionDetails sx={{padding: "0 20px 24px"}}>{children}</AccordionDetails>
            </Section>
        )
    }

    const identityMethod = identity ?? "UNKNOWN"
    const identitySummary = typedByHand
        ? faceToFace
            ? t("approvalsScreen.flow.identity.checked")
            : t("approvalsScreen.flow.identity.notChecked")
        : t(`approvalsScreen.idCheck.method.${identityMethod}`)
    const voterSummary =
        chosen === NO_VOTER
            ? t("approvalsScreen.flow.voter.noneChosen")
            : chosenCandidate
              ? `${voterName(chosenCandidate.voter)} · ${t("approvalsScreen.review.detailsMatch", {
                    count: chosenCandidate.matching,
                    total: chosenCandidate.details.length,
                })}`
              : t("approvalsScreen.flow.voter.notChosen")

    const detailRows = (profileAttributes ?? []).flatMap((attribute) => {
        const key = convertToCamelCase(attribute.name ?? "")
        const value = data[key] ?? ""
        // The middle name is always listed, also when the enrollment has none.
        return attribute.name && (value || key === MIDDLE_NAME)
            ? [
                  <tr key={attribute.name}>
                      <th scope="row">
                          {t(getAttributeLabel(attribute.display_name ?? attribute.name))}
                      </th>
                      <td>
                          {value
                              ? t(value, {defaultValue: displayValue(value, i18n.language)})
                              : displayValue(value, i18n.language)}
                      </td>
                  </tr>,
              ]
            : []
    })

    const recordedSection = decision ? (
        <ApprovalRecordedComparison
            decision={decision}
            comparedFields={comparedFields}
            fieldLabel={fieldLabel}
            decidedAt={formatDate(task.created_at)}
            outcome={ruleText}
        />
    ) : null

    const identityStep = (
        <>
            <Box sx={{display: "flex", alignItems: "center", gap: "12px", marginBottom: "12px"}}>
                <Box component="h4" sx={{margin: 0, fontSize: "15px"}}>
                    {t("approvalsScreen.idCheck.title")}
                </Box>
                <Tag
                    sx={
                        identity === EIdentityMethod.VERIFIED
                            ? {background: "#E7F8EF", borderColor: "#A9E0C3", color: "#0B6B43"}
                            : typedByHand
                              ? {background: "#FFF3CD", borderColor: "#F0D58C", color: "#7A5200"}
                              : undefined
                    }
                >
                    {t(`approvalsScreen.idCheck.method.${identityMethod}`)}
                </Tag>
            </Box>
            <Box sx={{marginBottom: "16px"}}>
                {identity === EIdentityMethod.VERIFIED
                    ? t("approvalsScreen.idCheck.verified")
                    : typedByHand
                      ? t("approvalsScreen.idCheck.typedByHand")
                      : t("approvalsScreen.idCheck.unknown")}
            </Box>
            {typedByHand && canDecide && (
                <Notice data-tone="warning" sx={{marginBottom: "16px"}}>
                    <WarningAmberIcon aria-hidden />
                    <div>
                        <NoticeTitle>{t("approvalsScreen.idCheck.faceToFaceTitle")}</NoticeTitle>
                        {t("approvalsScreen.idCheck.faceToFaceText")}
                        <FormControlLabel
                            sx={{display: "flex", marginTop: "8px"}}
                            control={
                                <Checkbox
                                    checked={faceToFace}
                                    onChange={(event) => setFaceToFace(event.target.checked)}
                                />
                            }
                            label={String(t("approvalsScreen.flow.identity.confirm"))}
                        />
                    </div>
                </Notice>
            )}
            <Box component="h4" sx={{margin: "24px 0 12px", fontSize: "15px"}}>
                {t("approvalsScreen.flow.identity.details")}
            </Box>
            <DetailsTable>
                <tbody>
                    {detailRows}
                    {supportReference && (
                        <tr>
                            <th scope="row">{t("approvalsScreen.review.supportReference")}</th>
                            <td>
                                <Box component="code" sx={{fontSize: "13px"}}>
                                    {supportReference}
                                </Box>
                            </td>
                        </tr>
                    )}
                    <tr>
                        <th scope="row">{t("approvalsScreen.review.applicationId")}</th>
                        <td>
                            <Box component="code" sx={{fontSize: "13px"}}>
                                {String(task.id)}
                            </Box>
                            <Tooltip
                                title={String(
                                    t(
                                        copied
                                            ? "approvalsScreen.review.copied"
                                            : "approvalsScreen.review.copy"
                                    )
                                )}
                            >
                                <IconButton
                                    size="small"
                                    aria-label={String(t("approvalsScreen.review.copy"))}
                                    onClick={copyId}
                                >
                                    <ContentCopyIcon sx={{fontSize: "16px"}} />
                                </IconButton>
                            </Tooltip>
                        </td>
                    </tr>
                </tbody>
            </DetailsTable>
        </>
    )

    const decideStep = (
        <Box sx={{maxWidth: "720px"}}>
            <Box
                role="radiogroup"
                aria-label={String(t("approvalsScreen.flow.steps.decide"))}
                sx={{display: "flex", flexDirection: "column", gap: "12px"}}
            >
                <OptionCard
                    data-selected={effectiveVerdict === "approve"}
                    data-disabled={!canApprove}
                >
                    <Radio
                        sx={{padding: "2px"}}
                        name="approval-verdict"
                        checked={effectiveVerdict === "approve"}
                        disabled={!canApprove}
                        onChange={() => setVerdict("approve")}
                    />
                    <CheckIcon sx={{color: "#0B6B43"}} aria-hidden />
                    <div>
                        <OptionTitle>{t("approvalsScreen.flow.decide.approve")}</OptionTitle>
                        <Muted>
                            {whyApproveIsOff ??
                                t("approvalsScreen.flow.decide.approveText", {
                                    voter: chosenCandidate ? voterName(chosenCandidate.voter) : "",
                                })}
                        </Muted>
                    </div>
                </OptionCard>
                {isPending && (
                    <OptionCard data-selected={effectiveVerdict === "reject"}>
                        <Radio
                            sx={{padding: "2px"}}
                            name="approval-verdict"
                            checked={effectiveVerdict === "reject"}
                            onChange={() => setVerdict("reject")}
                        />
                        <CloseIcon sx={{color: "#DC2626"}} aria-hidden />
                        <div>
                            <OptionTitle>{t("approvalsScreen.flow.decide.reject")}</OptionTitle>
                            <Muted>{t("approvalsScreen.flow.decide.rejectText")}</Muted>
                        </div>
                    </OptionCard>
                )}
            </Box>
            {isPending && effectiveVerdict === "reject" && (
                <Box sx={{margin: "24px 0 0 48px"}}>
                    <Box component="h4" sx={{margin: "0 0 8px", fontSize: "15px"}}>
                        {t("approvalsScreen.reject.rejectReason")}
                    </Box>
                    <Box
                        role="radiogroup"
                        aria-label={String(t("approvalsScreen.reject.rejectReason"))}
                    >
                        {Object.values(RejectReason).map((value) => (
                            <Box
                                component="label"
                                key={value}
                                sx={{display: "flex", gap: "8px", marginBottom: "8px"}}
                            >
                                <Radio
                                    sx={{padding: "2px", alignSelf: "flex-start"}}
                                    name="approval-reject-reason"
                                    checked={reason === value}
                                    onChange={() => setReason(value)}
                                />
                                <div>
                                    <OptionTitle sx={{fontSize: "14px"}}>
                                        {t(`approvalsScreen.reject.reasons.${value}`)}
                                    </OptionTitle>
                                    <Muted>{t(`approvalsScreen.reject.hint.${value}`)}</Muted>
                                </div>
                            </Box>
                        ))}
                    </Box>
                    {reason === RejectReason.OTHER ? (
                        <TextField
                            fullWidth
                            multiline
                            minRows={2}
                            sx={{marginTop: "8px"}}
                            label={String(t("approvalsScreen.reject.message"))}
                            value={message}
                            onChange={(event) => setMessage(event.target.value)}
                            error={messageMissing}
                            helperText={
                                messageMissing
                                    ? String(t("approvalsScreen.reject.messageRequired"))
                                    : undefined
                            }
                        />
                    ) : (
                        <Notice data-tone="neutral" sx={{marginTop: "8px"}}>
                            <div>
                                <Overline sx={{margin: "0 0 4px"}}>
                                    {t("approvalsScreen.reject.previewTitle")}
                                </Overline>
                                {t(`approvalsScreen.reject.preview.${reason}`)}
                            </div>
                        </Notice>
                    )}
                </Box>
            )}
        </Box>
    )

    const next = () => {
        const index = step ? STEPS.indexOf(step) : -1
        setStep(STEPS[Math.min(index + 1, STEPS.length - 1)])
    }

    return (
        <Box sx={{padding: "24px 16px 0"}}>
            <Box sx={{display: "flex", flexWrap: "wrap", alignItems: "center", gap: "16px"}}>
                <Avatar data-size="large" aria-hidden>
                    {initials(name)}
                </Avatar>
                <Box sx={{flexGrow: 1, minWidth: 0}}>
                    <Box component="h2" sx={{margin: 0, fontSize: "24px", fontWeight: 600}}>
                        {name}
                    </Box>
                    <Muted>
                        {[
                            data.email,
                            supportReference
                                ? t("approvalsScreen.list.reference", {reference: supportReference})
                                : "",
                            t("approvalsScreen.review.applied", {
                                date: formatDate(task.created_at),
                            }),
                            isPending
                                ? t("approvalsScreen.review.waiting", {
                                      time: waitingTime(task.created_at, now, t),
                                  })
                                : "",
                        ]
                            .filter((part) => part)
                            .join(" · ")}
                    </Muted>
                </Box>
                <ApprovalStatusChip status={status} />
            </Box>

            <Notice
                data-tone={isPending ? "warning" : isAccepted ? "success" : "neutral"}
                sx={{marginTop: "16px"}}
            >
                {isPending ? <WarningAmberIcon aria-hidden /> : <InfoOutlinedIcon aria-hidden />}
                <Box sx={{flexGrow: 1}}>
                    <NoticeTitle>
                        {isPending
                            ? t("approvalsScreen.review.whyTitle")
                            : t("approvalsScreen.review.decisionTitle")}
                    </NoticeTitle>
                    <Box sx={{maxWidth: "720px"}}>{why()}</Box>
                    {canOpenVoters && admittedVoterId && (
                        <AdmittedVoterLink
                            electionEventId={electionEventId}
                            voterId={admittedVoterId}
                        />
                    )}
                    {decision && (
                        <TagRow sx={{marginTop: "12px"}}>
                            <Overline sx={{margin: "0 4px 0 0"}}>{ruleText}</Overline>
                            {decision.rule !== null &&
                                conditionLabels(decision.conditions, t, fieldLabel).map((label) => (
                                    <Tag key={label}>{label}</Tag>
                                ))}
                            {policyOverride && (
                                <Tag
                                    sx={{
                                        background: "#FFF3CD",
                                        borderColor: "#F0D58C",
                                        color: "#7A5200",
                                    }}
                                >
                                    {t("approvalsScreen.review.policyTag")}
                                </Tag>
                            )}
                            {onViewRule && (
                                <Button
                                    variant="secondary"
                                    size="small"
                                    sx={{marginLeft: "auto", minHeight: "36px"}}
                                    onClick={() => task && onViewRule(task)}
                                >
                                    {t("approvalsScreen.review.seeRule")}
                                </Button>
                            )}
                        </TagRow>
                    )}
                </Box>
            </Notice>

            {canDecide ? (
                <>
                    <StepperFrame>
                        <Stepper aria-label={String(t("approvalsScreen.flow.stepsLabel"))}>
                            {STEPS.map((key, index) => (
                                <StepItem
                                    key={key}
                                    aria-current={step === key ? "step" : undefined}
                                    data-done={done(key)}
                                >
                                    <NumberBadge
                                        data-pending={step !== key && !done(key)}
                                        sx={{
                                            width: "24px",
                                            height: "24px",
                                            fontSize: "12px",
                                            // The line behind the badges, on narrow screens, meets their centre.
                                            boxSizing: "border-box",
                                        }}
                                    >
                                        {index + 1}
                                    </NumberBadge>
                                    {t(`approvalsScreen.flow.steps.${key}`)}
                                </StepItem>
                            ))}
                        </Stepper>
                    </StepperFrame>
                    {section("identity", identitySummary, identityStep)}
                    {section(
                        "voter",
                        voterSummary,
                        <>
                            {recordedSection}
                            {change && (
                                <Notice
                                    data-tone="warning"
                                    role="status"
                                    sx={{marginBottom: "16px"}}
                                >
                                    <WarningAmberIcon aria-hidden />
                                    <div>
                                        <NoticeTitle>
                                            {t("approvalsScreen.review.registryChanged.title")}
                                        </NoticeTitle>
                                        {changeText}
                                        {edit && editSeconds !== null && (
                                            <>
                                                {" "}
                                                {t(
                                                    "approvalsScreen.review.registryChanged.editedBy",
                                                    {
                                                        user: edit.username,
                                                        date: formatDate(
                                                            new Date(
                                                                editSeconds * 1000
                                                            ).toISOString()
                                                        ),
                                                    }
                                                )}
                                            </>
                                        )}
                                        <Box
                                            sx={{
                                                display: "flex",
                                                flexWrap: "wrap",
                                                gap: "16px",
                                                marginTop: "8px",
                                            }}
                                        >
                                            {canOpenVoters && changedVoter?.username && (
                                                <Link
                                                    component={RouterLink}
                                                    to={voterLinkTarget(
                                                        electionEventId,
                                                        changedVoter.username
                                                    )}
                                                    color="inherit"
                                                >
                                                    {t("approvalsScreen.review.openVoter")}
                                                </Link>
                                            )}
                                            {canReadLogs && (
                                                <Link
                                                    component={RouterLink}
                                                    to={voterEditsLogTarget(electionEventId)}
                                                    color="inherit"
                                                >
                                                    {t(
                                                        "approvalsScreen.review.registryChanged.openLog"
                                                    )}
                                                </Link>
                                            )}
                                        </Box>
                                        <Box sx={{marginTop: "8px"}}>
                                            <Muted>
                                                {t(
                                                    "approvalsScreen.review.registryChanged.recheck"
                                                )}
                                            </Muted>
                                        </Box>
                                    </div>
                                </Notice>
                            )}
                            <Box component="h4" sx={{margin: "0 0 8px", fontSize: "15px"}}>
                                {t("approvalsScreen.review.registryNow")}
                            </Box>
                            <ApprovalVoterStep
                                application={task}
                                enrolledBecause={enrolledBecause}
                                candidates={candidates}
                                comparedFields={comparedFields}
                                fieldLabel={fieldLabel}
                                chosen={chosen}
                                onChoose={(value) => {
                                    setChosen(value)
                                    setVerdict(null)
                                }}
                                search={search}
                                onSearch={setSearch}
                                loading={lookup.isLoading}
                                failed={lookup.isError}
                            />
                        </>
                    )}
                    {section("decide", "", decideStep)}
                </>
            ) : (
                <Box sx={{marginTop: "24px"}}>
                    {recordedSection}
                    {identityStep}
                </Box>
            )}

            <Footer>
                {backButton}
                {canDecide &&
                    (step !== "decide" ? (
                        <Button
                            onClick={next}
                            endIcon={<ArrowForwardIosIcon />}
                            sx={{minWidth: "220px"}}
                        >
                            {t("approvalsScreen.flow.continue")}
                        </Button>
                    ) : effectiveVerdict === "reject" ? (
                        <Button
                            disabled={sending || messageMissing}
                            onClick={reject}
                            sx={{
                                "minWidth": "220px",
                                "backgroundColor": "#DC2626",
                                "borderColor": "#DC2626",
                                "&:hover, &:focus": {backgroundColor: "#B91C1C"},
                            }}
                        >
                            {t("approvalsScreen.review.reject")}
                        </Button>
                    ) : (
                        <Button
                            disabled={sending || !canApprove || effectiveVerdict !== "approve"}
                            onClick={() => setConfirmApprove(true)}
                            sx={{minWidth: "220px"}}
                        >
                            {t("approvalsScreen.review.approve")}
                        </Button>
                    ))}
            </Footer>

            <Dialog
                variant="info"
                open={confirmApprove}
                title={String(t("approvalsScreen.review.approveDialog.title", {name}))}
                ok={String(t("approvalsScreen.review.approveDialog.confirm"))}
                cancel={String(t("common.label.cancel"))}
                handleClose={(result: boolean) => {
                    if (result) {
                        approve()
                    } else {
                        setConfirmApprove(false)
                    }
                }}
            >
                <p>{t("approvalsScreen.review.approveDialog.body")}</p>
                {chosenCandidate && (
                    <Notice data-tone="neutral" sx={{alignItems: "center"}}>
                        <Avatar aria-hidden>{initials(voterName(chosenCandidate.voter))}</Avatar>
                        <div>
                            <OptionTitle>{voterName(chosenCandidate.voter)}</OptionTitle>
                            <Muted>
                                {t("approvalsScreen.review.detailsMatch", {
                                    count: chosenCandidate.matching,
                                    total: chosenCandidate.details.length,
                                })}
                            </Muted>
                        </div>
                    </Notice>
                )}
                {typedByHand && faceToFace && (
                    <p>{t("approvalsScreen.review.approveDialog.checked")}</p>
                )}
                <Box component="p" sx={{marginBottom: 0}}>
                    <Muted>{t("approvalsScreen.review.approveDialog.irreversible")}</Muted>
                </Box>
            </Dialog>
        </Box>
    )
}
