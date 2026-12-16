// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useState, useContext, useMemo, useRef} from "react"
import {
    Link as RouterLink,
    useNavigate,
    useParams,
    redirect,
    useLocation,
    useSubmit,
} from "react-router-dom"
import {IBallotStyle, selectBallotStyleByElectionId} from "../store/ballotStyles/ballotStylesSlice"
import {useAppDispatch, useAppSelector} from "../store/hooks"
import {Box, CircularProgress} from "@mui/material"
import {
    PageLimit,
    Icon,
    IconButton,
    theme,
    BallotHash,
    Dialog,
    WarnBox,
    EWarnBoxAnnouncement,
} from "@sequentech/ui-essentials"
import {
    stringToHtml,
    escapeTranslationValues,
    IAuditableBallot,
    EVotingPortalAuditButtonCfg,
    IGraphQLActionError,
    EGraphQLInternalErrorMessage,
    EGraphQLErrorCode,
    IAuditableSingleBallot,
    IAuditableMultiBallot,
    ECastVoteGoldLevelPolicy,
    EElectionEventContestEncryptionPolicy,
    IHashableBallot,
    areAllContestsAcclaimed,
    getContestClassName,
} from "@sequentech/ui-core"
import {styled} from "@mui/material/styles"
import Typography from "@mui/material/Typography"
import {
    faCircleQuestion,
    faAngleLeft,
    faAngleRight,
    faFire,
} from "@fortawesome/free-solid-svg-icons"
import {useTranslation} from "react-i18next"
import Button from "@mui/material/Button"
import {
    EBallotAuditStatus,
    clearAuditableBallot,
    selectAuditableBallot,
    selectBallotAuditStatus,
} from "../store/auditableBallots/auditableBallotsSlice"
import {Question} from "../components/Question/Question"
import {useMutation, useQuery} from "@apollo/client/react"
import {INSERT_CAST_VOTE} from "../queries/InsertCastVote"
import {GetElectionEventQuery, InsertCastVoteMutation, GetElectionsQuery} from "../gql/graphql"
import {GET_ELECTIONS} from "../queries/GetElections"
import {provideBallotService} from "../services/BallotService"
import {ICastVote, addCastVotes} from "../store/castVotes/castVotesSlice"
import {TenantEventType} from ".."
import {useRootBackLink} from "../hooks/root-back-link"
import {
    CastBallotsErrorType,
    VotingPortalErrorType,
    WasmCastBallotsErrorType,
} from "../services/VotingPortalError"
import {IBallotError} from "../types/errors"
import Stepper from "../components/Stepper"
import {selectBallotSelectionByElectionId} from "../store/ballotSelections/ballotSelectionsSlice"
import {
    sortContestList,
    hashBallot,
    hashMultiBallot,
    IHashableSingleBallot,
    IHashableMultiBallot,
} from "@sequentech/ui-core"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {AuthContext} from "../providers/AuthContextProvider"
import {
    SessionBallotData,
    clearSessionStorageBallotData,
    BALLOT_DATA_KEY,
    BALLOT_DATA_EXPIRATION_KEY,
} from "../store/castVotes/sessionBallotData"
import {
    selectConfirmationScreenData,
    setConfirmationScreenData,
} from "../store/castVotes/confirmationScreenDataSlice"
import {selectElectionById} from "../store/elections/electionsSlice"
import {completeAcclaimedElection, isDeclineToVoteByElectionId} from "../store/extra/extraSlice"
import {useBallotStyleSlates} from "../hooks/useBallotStyleSlates"
import {BallotSlatesProvider} from "../providers/BallotSlatesProvider"
import {isSameBallotSelection} from "../services/BallotSelectionComparison"
import {getBallotReviewSummary} from "../services/ReviewSummary"
import {ReviewContestFooter} from "../components/ReviewSummary/ReviewContestFooter"
import {ReviewSelectionSummary} from "../components/ReviewSummary/ReviewSelectionSummary"
import {SlateBallotCount} from "../components/SlateChooser/SlateBallotSummary"
import UnfilledContestsDialog from "../components/UnfilledContestsDialog/UnfilledContestsDialog"
import {getUnfilledContests, IUnfilledContest} from "../services/UnfilledContests"

const StyledTitle = styled(Typography)<{component?: React.ElementType}>`
    margin-top: 25.5px;
    display: flex;
    flex-direction: row;
    gap: 16px;
`

const ActionsContainer = styled(Box)`
    display: flex;
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    gap: 2px;
`

const StyledButton = styled(Button)`
    display: flex;
    padding: 5px;

    span {
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
        padding: 5px;
    }
` as typeof Button

const StyledIcon = styled(Icon)`
    min-width: 14px;
    padding: 5px;
`

const BallotIdHelpDialog = styled(Dialog)`
    @media (min-width: 601px) {
        .MuiDialogActions-root.has-middle > .cancel-button,
        .MuiDialogActions-root.has-middle > .audit-button {
            flex: 1 1 0;
            min-width: 0;
            width: auto;
        }
    }
`

const StyledCircularProgress = styled(CircularProgress)`
    width: 14px !important;
    height: 14px !important;
`

interface AuditButtonProps {
    onClick: () => void
}

const AuditButton: React.FC<AuditButtonProps> = ({onClick}) => {
    const {t} = useTranslation()

    return (
        <StyledButton
            className="audit-button"
            sx={{width: {xs: "100%", sm: "200px"}}}
            variant="warning"
            onClick={onClick}
        >
            <Icon className="audit-button-icon" icon={faFire} size="sm" />
            <Box className="audit-button-label">{t("reviewScreen.auditButton")}</Box>
        </StyledButton>
    )
}

interface AuditBallotHelpDialogProps {
    auditBallotHelp: boolean
    handleClose: (value: boolean) => void
}

const AuditBallotHelpDialog: React.FC<AuditBallotHelpDialogProps> = ({
    auditBallotHelp,
    handleClose,
}) => {
    const {t} = useTranslation()

    return (
        <Dialog
            className="audit-ballot-dialog"
            handleClose={handleClose}
            open={auditBallotHelp}
            title={t("reviewScreen.auditBallotHelpDialog.title")}
            ok={t("reviewScreen.auditBallotHelpDialog.ok")}
            cancel={t("reviewScreen.auditBallotHelpDialog.cancel")}
            variant="warning"
            maxWidth="md"
        >
            {stringToHtml(t("reviewScreen.auditBallotHelpDialog.content"))}
        </Dialog>
    )
}

interface LoadingOrCastButtonProps {
    onClick: () => void
    className?: string
    isCastingBallot: boolean
    isFullyAcclaimed: boolean
}

const LoadingOrCastButton: React.FC<LoadingOrCastButtonProps> = ({
    onClick,
    isCastingBallot,
    className,
    isFullyAcclaimed,
}) => {
    const {t} = useTranslation()

    return (
        <StyledButton
            className={className}
            sx={{margin: "auto 0", width: {xs: "100%", sm: "200px"}}}
            disabled={isCastingBallot}
            onClick={onClick}
        >
            <Box className="cast-ballot-label">
                {t(
                    isFullyAcclaimed
                        ? "reviewScreen.acclamation.finishButton"
                        : "reviewScreen.castBallotButton"
                )}
            </Box>
            {isCastingBallot ? (
                <StyledCircularProgress className="cast-ballot-progress" color="inherit" />
            ) : (
                <StyledIcon className="cast-ballot-icon" icon={faAngleRight} size="sm" />
            )}
        </StyledButton>
    )
}

const useAddFakeCastVote = (tenantId: string | undefined, eventId: string | undefined) => {
    const dispatch = useAppDispatch()
    return () => {
        const newCastVote: ICastVote = {
            id: eventId ?? "",
            tenant_id: tenantId ?? "",
            election_id: eventId,
            area_id: eventId,
            created_at: null,
            last_updated_at: null,
            annotations: null,
            labels: null,
            content: "",
            cast_ballot_signature: "",
            voter_id_string: null,
            election_event_id: eventId ?? "",
        }
        console.log("faking casting demo vote")
        dispatch(addCastVotes([newCastVote]))
    }
}

const useTryInsertCastVote = () => {
    const {t} = useTranslation()
    const [insertCastVote] = useMutation<InsertCastVoteMutation>(INSERT_CAST_VOTE)
    const dispatch = useAppDispatch()

    return async (
        electionId: string,
        ballotId: string,
        content: string,
        setErrorMsg: (msg: string) => void
    ) => {
        try {
            let result = await insertCastVote({
                variables: {
                    electionId,
                    ballotId,
                    content,
                },
            })

            if (result.error) {
                console.log(result.error?.message)
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.UNABLE_TO_FETCH_DATA}`))
                return false
            }

            let newCastVote = result.data?.insert_cast_vote
            if (newCastVote) {
                dispatch(addCastVotes([newCastVote]))
            }
            return true
        } catch (error) {
            console.log(error)
            let castError = error as IGraphQLActionError
            let errorExtensions = castError?.graphQLErrors?.[0]?.extensions
            if (castError?.message?.includes("internal error")) {
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.INTERNAL_ERROR}`)) // can happen if the backend panics
            } else if (errorExtensions?.code) {
                let errorCode = errorExtensions?.code
                console.log(castError.name, castError.message)
                let internalErrMessage =
                    castError?.graphQLErrors?.[0]?.extensions?.internal?.error?.message
                console.log(errorCode, internalErrMessage)
                if (
                    errorCode === EGraphQLErrorCode.UNEXPECTED &&
                    internalErrMessage === EGraphQLInternalErrorMessage.TIMEOUT_ERROR
                ) {
                    setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE_TIMEOUT}`))
                } else {
                    setErrorMsg(
                        t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}_${errorCode}`)
                    )
                }
            } else if (
                error &&
                typeof error === "object" &&
                "networkError" in error &&
                error.networkError
            ) {
                console.log(
                    (error as any).name,
                    (error as any).message,
                    (error as any).cause,
                    (error as any).networkError
                )
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NETWORK_ERROR}`))
            } else {
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}`)) // Generic error
            }
            return false
        }
    }
}

interface ActionButtonProps {
    ballotStyle: IBallotStyle
    auditableBallot?: IAuditableBallot
    auditButtonCfg: EVotingPortalAuditButtonCfg
    castVoteConfirmModal: boolean
    ballotId: string
    setErrorMsg: (msg: string) => void
    isGoldenPolicy: boolean
    isMultiContest: boolean
    isDeclineToVote: boolean
    isBlankBallot: boolean
    isFullyAcclaimed: boolean
    unfilledContests: Array<IUnfilledContest>
}

const ActionButtons: React.FC<ActionButtonProps> = ({
    ballotStyle,
    auditableBallot,
    auditButtonCfg,
    castVoteConfirmModal,
    ballotId,
    setErrorMsg,
    isGoldenPolicy,
    isMultiContest,
    isDeclineToVote,
    isBlankBallot,
    isFullyAcclaimed,
    unfilledContests,
}) => {
    const {t} = useTranslation()
    const navigate = useNavigate()
    const location = useLocation()
    const [auditBallotHelp, setAuditBallotHelp] = useState<boolean>(false)
    const isCastingBallot = useRef<boolean>(false)
    const [isConfirmCastVoteModal, setConfirmCastVoteModal] = React.useState<boolean>(false)
    const [isUnfilledContestsModal, setUnfilledContestsModal] = useState<boolean>(false)
    const {tenantId, eventId} = useParams<TenantEventType>()
    const {toHashableBallot, toHashableMultiBallot} = provideBallotService()
    const submit = useSubmit()
    // Whether a ballot is really cast must not depend on the preview flag in
    // session storage, which outlives the preview. A preview runs with
    // DISABLE_AUTH, which already keeps it from casting.
    const isDemo = !!ballotStyle?.ballot_eml?.public_key?.is_demo
    const {globalSettings} = useContext(SettingsContext)
    const authContext = useContext(AuthContext)
    const {isGoldUser, reauthWithGold} = authContext
    const addFakeCastVote = useAddFakeCastVote(tenantId, eventId)
    const tryInsertCastVote = useTryInsertCastVote()
    const dispatch = useAppDispatch()

    const handleClose = (value: boolean) => {
        setAuditBallotHelp(false)
        if (value) {
            navigate(
                `/tenant/${tenantId}/event/${eventId}/election/${ballotStyle.election_id}/audit${location.search}`
            )
        }
    }

    const handleCloseCastVoteDialog = (value: boolean) => {
        setConfirmCastVoteModal(false)
        if (value) {
            castBallotAction()
        }
    }

    const castBallot = async () => {
        try {
            await castBallotAction()
        } catch (error) {
            isCastingBallot.current = false
            console.error(error)
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.UNKNOWN_ERROR}`))
        }
    }

    const handleCloseUnfilledContestsDialog = async (value: boolean) => {
        setUnfilledContestsModal(false)
        if (value) {
            await castBallot()
        }
    }

    // Asked again on every cast: the answer is not kept, so a voter who goes
    // back to edit and returns with unfilled positions confirms them anew.
    const onCast = async () => {
        if (unfilledContests.length > 0) {
            setUnfilledContestsModal(true)
        } else if (castVoteConfirmModal && !isFullyAcclaimed) {
            setConfirmCastVoteModal(true)
        } else {
            await castBallot()
        }
    }

    const storeBallotDataAndReauth = async (ballotData: SessionBallotData) => {
        const errorType = VotingPortalErrorType.UNABLE_TO_CAST_BALLOT
        try {
            // Set a 5-minute expiration for security
            const FIVE_MINUTES = 5 * 60 * 1000
            // Store the data with expiration info
            sessionStorage.setItem(BALLOT_DATA_KEY, JSON.stringify(ballotData))
            sessionStorage.setItem(
                BALLOT_DATA_EXPIRATION_KEY,
                (Date.now() + FIVE_MINUTES).toString()
            )
        } catch (e) {
            console.error("Error saving ballotData to sessionStorage", e)
            clearSessionStorageBallotData()
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.SESSION_STORAGE_ERROR}`))
            return submit({error: errorType}, {method: "post"})
        }
        try {
            const baseUrl = new URL(window.location.href)
            await reauthWithGold(baseUrl.toString())
            return submit(null, {method: "post"})
        } catch (error) {
            console.error("Re-authentication failed:", error)
            clearSessionStorageBallotData()
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.REAUTH_FAILED}`))
            return submit({error: errorType}, {method: "post"})
        }
    }

    // A cast ballot can't be audited any more, so only what the confirmation
    // screen shows is kept.
    const confirmCastBallot = () => {
        dispatch(
            setConfirmationScreenData({
                electionId: ballotStyle.election_id,
                confirmationScreenData: {ballotId, isDemo, auditButtonCfg},
            })
        )
        dispatch(clearAuditableBallot(ballotStyle.election_id))
        return submit(null, {method: "post"})
    }

    const castBallotAction = async () => {
        if (isCastingBallot.current) {
            return
        }
        // A fully acclaimed election produces no ballot, so there is nothing
        // to encrypt, hash or cast: the voter goes straight to confirmation.
        if (isFullyAcclaimed) {
            isCastingBallot.current = true
            dispatch(completeAcclaimedElection(ballotStyle.election_id))
            return submit(null, {method: "post"})
        }
        const errorType = VotingPortalErrorType.UNABLE_TO_CAST_BALLOT
        isCastingBallot.current = true
        if (isDemo || globalSettings.DISABLE_AUTH) {
            if (isGoldenPolicy) {
                // Save contests to session storage and perform reauthentication
                const ballotData: SessionBallotData = {
                    ballotId,
                    auditButtonCfg,
                    electionId: ballotStyle.election_id,
                    isDemo: true,
                    ballot: JSON.stringify("{}"),
                    timestamp: Date.now(), // Add timestamp for expiration check
                }
                return await storeBallotDataAndReauth(ballotData)
            } else {
                addFakeCastVote()
                return confirmCastBallot()
            }
        }

        let hashableBallot: IHashableSingleBallot | IHashableMultiBallot | undefined
        try {
            hashableBallot = isMultiContest
                ? toHashableMultiBallot(auditableBallot as IAuditableMultiBallot)
                : toHashableBallot(auditableBallot as IAuditableSingleBallot)
        } catch (error) {
            isCastingBallot.current = false
            console.error(error)
            let ballotError = (error as IBallotError) || undefined
            if (ballotError?.error_type) {
                setErrorMsg(t(`reviewScreen.error.${ballotError.error_type}`))
            } else {
                setErrorMsg(
                    t(`reviewScreen.error.${CastBallotsErrorType.TO_HASHABLE_BALLOT_ERROR}`)
                )
            }

            return submit({error: errorType}, {method: "post"})
        }

        /**
         * For high-security elections (golden policy):
         * 1. Save ballot information to browser session storage
         * 2. Perform secondary authentication ("reauthentication")
         * 3. Submit ballot only after successful verification of voter's identity
         */
        if (isGoldenPolicy) {
            // Save contests to session storage and perform reauthentication
            const ballotData: SessionBallotData = {
                ballotId,
                auditButtonCfg,
                electionId: ballotStyle.election_id,
                isDemo,
                ballot: JSON.stringify(hashableBallot),
                timestamp: Date.now(), // Add timestamp for expiration check
            }
            return await storeBallotDataAndReauth(ballotData)
        }

        if (
            !(await tryInsertCastVote(
                ballotStyle.election_id,
                ballotId,
                JSON.stringify(hashableBallot),
                setErrorMsg
            ))
        ) {
            isCastingBallot.current = false
            return submit({error: errorType}, {method: "post"})
        }
        return confirmCastBallot()
    }

    const backNavigateTo = isDeclineToVote
        ? `/tenant/${tenantId}/event/${eventId}/election/${ballotStyle.election_id}/start${location.search}`
        : `/tenant/${tenantId}/event/${eventId}/election/${ballotStyle.election_id}/vote${location.search}`
    return (
        <Box className="review-actions" sx={{marginBottom: "10px", marginTop: "10px"}}>
            {auditButtonCfg === EVotingPortalAuditButtonCfg.SHOW ? (
                <AuditBallotHelpDialog
                    auditBallotHelp={auditBallotHelp}
                    handleClose={handleClose}
                />
            ) : null}
            <ActionsContainer className="actions-container">
                <StyledButton
                    className="edit-ballot-button"
                    component={RouterLink}
                    to={backNavigateTo}
                    sx={{margin: "auto 0", width: {xs: "100%", sm: "200px"}}}
                >
                    <Icon className="edit-ballot-icon" icon={faAngleLeft} size="sm" />
                    <Box className="edit-ballot-label">{t("reviewScreen.backButton")}</Box>
                </StyledButton>
                {auditButtonCfg === EVotingPortalAuditButtonCfg.SHOW && !isFullyAcclaimed ? (
                    <AuditButton onClick={() => setAuditBallotHelp(true)} />
                ) : null}
                <LoadingOrCastButton
                    className="cast-ballot-button"
                    isCastingBallot={isCastingBallot.current}
                    isFullyAcclaimed={isFullyAcclaimed}
                    onClick={onCast}
                />
            </ActionsContainer>
            <UnfilledContestsDialog
                open={isUnfilledContestsModal}
                unfilledContests={unfilledContests}
                handleClose={handleCloseUnfilledContestsDialog}
            />
            <Dialog
                className="confirm-cast-ballot-dialog"
                handleClose={handleCloseCastVoteDialog}
                open={isConfirmCastVoteModal}
                title={t(
                    isBlankBallot
                        ? "reviewScreen.confirmCastBlankBallotDialog.title"
                        : "reviewScreen.confirmCastVoteDialog.title"
                )}
                ok={t(
                    isBlankBallot
                        ? "reviewScreen.confirmCastBlankBallotDialog.ok"
                        : "reviewScreen.confirmCastVoteDialog.ok"
                )}
                cancel={t(
                    isBlankBallot
                        ? "reviewScreen.confirmCastBlankBallotDialog.cancel"
                        : "reviewScreen.confirmCastVoteDialog.cancel"
                )}
                variant="info"
            >
                {stringToHtml(
                    t(
                        isBlankBallot
                            ? "reviewScreen.confirmCastBlankBallotDialog.content"
                            : "reviewScreen.confirmCastVoteDialog.content"
                    )
                )}
            </Dialog>
        </Box>
    )
}

export const ReviewScreen: React.FC = () => {
    const {electionId} = useParams<{electionId?: string}>()
    const ballotStyle = useAppSelector(selectBallotStyleByElectionId(String(electionId)))
    // When every contest is acclaimed there is no ballot at all: no
    // encryption, no cast vote and no ballot id to show or audit.
    const isFullyAcclaimed = areAllContestsAcclaimed(ballotStyle?.ballot_eml.contests)
    const location = useLocation()
    const auditableBallot = useAppSelector(selectAuditableBallot(String(electionId)))
    const auditStatus = useAppSelector(selectBallotAuditStatus(String(electionId)))
    const confirmationScreenData = useAppSelector(selectConfirmationScreenData(String(electionId)))
    // Set on arrival only: the cast itself leaves this screen through its submit.
    const [isBackAfterCast] = useState(!auditableBallot && !!confirmationScreenData)
    const [auditBallotHelp, setAuditBallotHelp] = useState<boolean>(false)
    const [openBallotIdHelp, setOpenBallotIdHelp] = useState(false)
    const [openReviewScreenHelp, setReviewScreenHelp] = useState(false)
    const {
        interpretContestSelection,
        interpretMultiContestSelection,
        decodeAuditableBallot,
        decodeAuditableMultiBallot,
    } = provideBallotService()
    const {t} = useTranslation()
    const backLink = useRootBackLink()
    const navigate = useNavigate()
    const submit = useSubmit()
    const {tenantId, eventId} = useParams<TenantEventType>()
    const [errorMsg, setErrorMsg] = useState<string>()
    const authContext = useContext(AuthContext)
    const {isGoldUser, reauthWithGold} = authContext
    const isCastingBallot = useRef<boolean>(false)
    const {globalSettings} = useContext(SettingsContext)
    const slates = useBallotStyleSlates(ballotStyle)
    const dispatch = useAppDispatch()
    const addFakeCastVote = useAddFakeCastVote(tenantId, eventId)
    const tryInsertCastVote = useTryInsertCastVote()
    const electionFromRedux = useAppSelector(selectElectionById(String(electionId)))
    const isDeclineToVote = useAppSelector(isDeclineToVoteByElectionId(String(electionId)))
    const {data: dataElections, error: errorElections} = useQuery<GetElectionsQuery>(
        GET_ELECTIONS,
        {
            variables: {
                electionIds: electionId ? [electionId] : [],
            },
            skip: globalSettings.DISABLE_AUTH || electionFromRedux !== undefined, // Skip query if we can get the election from redux (golden user cant)
        }
    )

    useEffect(() => {
        if (!errorElections) return

        const isNetworkError =
            errorElections.name === "NetworkError" ||
            errorElections.message.includes("fetch") ||
            errorElections.message.includes("network")

        if (isNetworkError) {
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NETWORK_ERROR}`))
        } else {
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.UNABLE_TO_FETCH_DATA}`))
        }
    }, [errorElections, t])

    const isGoldenPolicy = useMemo(() => {
        return electionFromRedux !== undefined
            ? electionFromRedux?.presentation?.cast_vote_gold_level ===
                  ECastVoteGoldLevelPolicy.GOLD_LEVEL
            : dataElections?.sequent_backend_election?.some(
                  (item) =>
                      item?.id === electionId &&
                      item?.presentation?.cast_vote_gold_level ===
                          ECastVoteGoldLevelPolicy.GOLD_LEVEL
              )
    }, [electionFromRedux, dataElections])

    console.log(electionFromRedux !== undefined)

    const auditButtonCfg =
        ballotStyle?.ballot_eml?.election_presentation?.audit_button_cfg ??
        EVotingPortalAuditButtonCfg.SHOW
    const castVoteConfirmModal =
        ballotStyle?.ballot_eml?.election_presentation?.cast_vote_confirm ?? false

    const isMultiContest =
        auditableBallot?.config.election_event_presentation?.contest_encryption_policy ==
        EElectionEventContestEncryptionPolicy.MULTIPLE_CONTESTS
    const hashableBallot = auditableBallot
        ? isMultiContest
            ? hashMultiBallot(auditableBallot as IAuditableMultiBallot)
            : hashBallot(auditableBallot as IAuditableSingleBallot)
        : undefined

    const ballotId = useMemo(() => {
        return auditableBallot && hashableBallot ? hashableBallot : undefined
    }, [auditableBallot, hashableBallot])

    const selectionState = useAppSelector(
        selectBallotSelectionByElectionId(ballotStyle?.election_id ?? "")
    )

    const isBlankBallot = Boolean(
        selectionState?.length && selectionState.every((contest) => contest.is_blank_ballot)
    )

    // The review shows the selections in the store and casts the encrypted
    // ballot. They differ when the selections changed after encrypting, for
    // example through the browser history. Only a ballot that was not audited
    // and is known to hold those selections can be cast; any other one has to
    // be encrypted again.
    const mustEncryptAgain = useMemo(() => {
        if (!auditableBallot) {
            return false
        }
        if (auditStatus !== EBallotAuditStatus.PREPARED || !selectionState) {
            return true
        }
        try {
            const encryptedSelection = isMultiContest
                ? decodeAuditableMultiBallot(auditableBallot as IAuditableMultiBallot)
                : decodeAuditableBallot(auditableBallot as IAuditableSingleBallot)
            return !encryptedSelection || !isSameBallotSelection(encryptedSelection, selectionState)
        } catch (error) {
            console.log(`Error decoding the ballot under review: ${error}`)
            return true
        }
    }, [auditableBallot, auditStatus, selectionState, isMultiContest])

    const electionPath = `/tenant/${tenantId}/event/${eventId}/election/${electionId}`
    const votePath = `${electionPath}/vote${location.search}`
    const editPath = isDeclineToVote ? `${electionPath}/start${location.search}` : votePath

    useEffect(() => {
        if (mustEncryptAgain) {
            navigate(editPath, {replace: true})
        } else if (isBackAfterCast) {
            navigate(`${electionPath}/confirmation${location.search}`, {replace: true})
        }
    }, [mustEncryptAgain, isBackAfterCast, navigate, editPath, electionPath, location.search])

    const errorSelectionState = useMemo(() => {
        // Without the ballot, as once it is cast, its encryption policy is unknown.
        if (
            !auditableBallot ||
            !selectionState ||
            !ballotStyle ||
            isFullyAcclaimed ||
            mustEncryptAgain
        ) {
            return []
        }
        return isMultiContest
            ? interpretMultiContestSelection(selectionState, ballotStyle.ballot_eml)
            : interpretContestSelection(selectionState, ballotStyle.ballot_eml)
    }, [auditableBallot, selectionState, isMultiContest, ballotStyle?.ballot_eml, mustEncryptAgain])

    const reviewSummary = useMemo(
        () =>
            ballotStyle && slates.resolved?.slates.length && !isDeclineToVote && !isFullyAcclaimed
                ? getBallotReviewSummary(
                      ballotStyle.ballot_eml.contests,
                      slates.resolved,
                      selectionState
                  )
                : undefined,
        [ballotStyle, slates.resolved, selectionState, isDeclineToVote, isFullyAcclaimed]
    )

    if (ballotId && auditableBallot?.ballot_hash && ballotId !== auditableBallot?.ballot_hash) {
        // errorMsg is rendered as HTML below, so its interpolated values are escaped
        setErrorMsg(
            t(
                `reviewScreen.error.${CastBallotsErrorType.INCONSISTENT_HASH}`,
                escapeTranslationValues({
                    ballotId,
                    auditableBallotHash: auditableBallot.ballot_hash,
                })
            )
        )
    }

    const handleCloseDialogAuditHelp = (value: boolean) => {
        setAuditBallotHelp(false)
        if (value) {
            navigate(
                `/tenant/${tenantId}/event/${eventId}/election/${ballotStyle?.election_id}/audit${location.search}`
            )
        }
    }

    // Dismiss only. Auditing is reached from AuditButton, which confirms through
    // AuditBallotHelpDialog first; this dialog used to navigate there too, which
    // is the duplicate audit trigger reported in META-12776. Matches how
    // AuditScreen renders the same dialog.
    function handleCloseDialogIdHelp() {
        setOpenBallotIdHelp(false)
    }

    const getBallotDataFromSessionStorage = () => {
        let ballotData: SessionBallotData | undefined
        let expirationTime: number | undefined
        const storedExpirationTime = sessionStorage.getItem(BALLOT_DATA_EXPIRATION_KEY)
        const storedData = sessionStorage.getItem(BALLOT_DATA_KEY)

        if (!storedExpirationTime || !storedData) {
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.SESSION_STORAGE_ERROR}`))
            return undefined
        }

        expirationTime = parseInt(storedExpirationTime, 10)
        if (expirationTime && Date.now() > expirationTime) {
            // Data has expired, clean up and return error
            console.error("Re-authentication failed: EXPIRED")
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.SESSION_EXPIRED}`))
            return undefined
        }

        try {
            ballotData = JSON.parse(storedData) as SessionBallotData
        } catch (error) {
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.PARSE_BALLOT_DATA_ERROR}`))
            return undefined
        }

        if (!ballotData || !ballotData.ballotId || !ballotData.electionId || !ballotData.ballot) {
            setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NOT_VALID_BALLOT_DATA_ERROR}`))
            return undefined
        }

        return ballotData
    }

    // Cast the ballot automatically after reauth with golden user
    const goldenUserCastBallotAction = async () => {
        if (isCastingBallot.current) {
            return
        }
        isCastingBallot.current = true
        const errorType = VotingPortalErrorType.UNABLE_TO_CAST_BALLOT
        const ballotData = getBallotDataFromSessionStorage()

        if (!ballotData) {
            isCastingBallot.current = false
            clearSessionStorageBallotData()
            return submit({error: errorType}, {method: "post"})
        }

        // Restore confirmation data after the reauthentication reload.
        const restoreConfirmationScreenData = () =>
            dispatch(
                setConfirmationScreenData({
                    electionId: ballotData.electionId,
                    confirmationScreenData: {
                        ballotId: ballotData.ballotId,
                        isDemo: ballotData.isDemo,
                        auditButtonCfg: ballotData.auditButtonCfg,
                    },
                })
            )

        if (ballotData?.isDemo) {
            addFakeCastVote()
            restoreConfirmationScreenData()
            clearSessionStorageBallotData()
            isCastingBallot.current = false
            return submit(null, {method: "post"})
        }

        if (
            !(await tryInsertCastVote(
                ballotData.electionId,
                ballotData.ballotId,
                ballotData.ballot,
                setErrorMsg
            ))
        ) {
            isCastingBallot.current = false
            return submit({error: errorType}, {method: "post"})
        }

        restoreConfirmationScreenData()
        clearSessionStorageBallotData()
        return submit(null, {method: "post"})
    }

    // Selectively clear ballot-related session data when component mounts
    useEffect(() => {
        // Only clear session data if we're not in the middle of a golden policy flow
        if (!isGoldUser() && !ballotStyle && !auditableBallot && !selectionState) {
            clearSessionStorageBallotData()
        }
    }, [])

    useEffect(() => {
        if (
            (!ballotStyle || !auditableBallot || !selectionState) &&
            isGoldenPolicy &&
            !isFullyAcclaimed &&
            !isBackAfterCast
        ) {
            if (isGoldUser()) {
                if (!isCastingBallot.current) {
                    goldenUserCastBallotAction()
                    clearSessionStorageBallotData()
                }
            } else {
                // If not a gold user but golden policy is required, redirect to election chooser
                navigate(`/tenant/${tenantId}/event/${eventId}/election-chooser`)
            }
        } else {
            console.log("Normal flow")
        }
    }, [ballotStyle, selectionState, auditableBallot, isGoldenPolicy, isFullyAcclaimed])

    if (mustEncryptAgain) {
        return <CircularProgress className="review-progress" aria-label={t("a11y.loading")} />
    }

    if (!ballotStyle || (!auditableBallot && !isFullyAcclaimed)) {
        return errorMsg ? (
            <Box className="review-error-screen" sx={{margin: "auto 0"}}>
                {/* The only message on the screen, and it blocks the voter from
                    casting, so it interrupts rather than waiting for a pause. */}
                <WarnBox
                    className="cast-ballot-error"
                    variant="error"
                    announcement={EWarnBoxAnnouncement.ASSERTIVE}
                >
                    {stringToHtml(errorMsg)}
                </WarnBox>
                <Box
                    className="review-error-actions"
                    sx={{
                        display: "flex",
                        justifyContent: "center",
                        width: "100%",
                        marginTop: "16px",
                    }}
                >
                    <StyledButton
                        className="back-button"
                        component={RouterLink}
                        to={backLink}
                        sx={{margin: "auto 0", width: {xs: "100%", sm: "200px"}}}
                    >
                        <Icon className="back-button-icon" icon={faAngleLeft} size="sm" />
                        <Box className="back-button-label">{t("reviewScreen.backButton")}</Box>
                    </StyledButton>
                </Box>
            </Box>
        ) : (
            <CircularProgress className="review-progress" aria-label={t("a11y.loading")} />
        )
    }

    const contestsOrderType = ballotStyle?.ballot_eml.election_presentation?.contests_order
    const contests = sortContestList(ballotStyle.ballot_eml.contests, contestsOrderType)
    const defaultLanguageCode =
        ballotStyle.ballot_eml.election_presentation?.language_conf?.default_language_code ??
        ballotStyle.ballot_eml.election_event_presentation?.language_conf?.default_language_code
    // A voter who declined to vote already confirmed leaving the ballot empty.
    const unfilledContests = isDeclineToVote
        ? []
        : getUnfilledContests(contests, errorSelectionState)

    const contestList = contests.map((question, index) => {
        const count = reviewSummary?.contests[question.id]
        return (
            <Box
                key={question.id}
                className={`contest-container contest-${index} ${getContestClassName(question.external_id)}`.trim()}
            >
                <Question
                    ballotStyle={ballotStyle}
                    question={question}
                    isReview={true}
                    setDecodedContests={() => undefined}
                    errorSelectionState={errorSelectionState}
                    isDeclineToVote={isDeclineToVote}
                    isBlankBallot={isBlankBallot}
                />
                {count ? (
                    <ReviewContestFooter contest={question} count={count} to={votePath} />
                ) : null}
            </Box>
        )
    })

    return (
        <BallotSlatesProvider slates={slates.config}>
            <PageLimit maxWidth="lg" className="review-screen screen">
                {auditButtonCfg === EVotingPortalAuditButtonCfg.NOT_SHOW ||
                isFullyAcclaimed ? null : (
                    <BallotHash
                        hash={ballotId || ""}
                        copyLabels={{
                            copy: t("reviewScreen.copyBallotId"),
                            copied: t("reviewScreen.ballotIdCopied"),
                            error: t("reviewScreen.ballotIdCopyError"),
                        }}
                        helpButtonLabel={t("reviewScreen.ballotIdHelpDialog.title")}
                        onHelpClick={() => setOpenBallotIdHelp(true)}
                    />
                )}
                <BallotIdHelpDialog
                    className="review-ballot-id-help-dialog"
                    handleClose={handleCloseDialogIdHelp}
                    open={openBallotIdHelp}
                    title={t("reviewScreen.ballotIdHelpDialog.title")}
                    maxWidth="md"
                    middleActions={
                        auditButtonCfg === EVotingPortalAuditButtonCfg.SHOW_IN_HELP
                            ? [
                                  <AuditButton
                                      key={"audit-button"}
                                      onClick={() => {
                                          setOpenBallotIdHelp(false)
                                          setAuditBallotHelp(true)
                                      }}
                                  />,
                              ]
                            : []
                    }
                    cancel={t("reviewScreen.ballotIdHelpDialog.cancel")}
                    variant="info"
                >
                    {stringToHtml(t("reviewScreen.ballotIdHelpDialog.content"))}
                </BallotIdHelpDialog>
                {auditButtonCfg === EVotingPortalAuditButtonCfg.SHOW_IN_HELP &&
                !isFullyAcclaimed ? (
                    <AuditBallotHelpDialog
                        auditBallotHelp={auditBallotHelp}
                        handleClose={handleCloseDialogAuditHelp}
                    />
                ) : null}
                <Box className="stepper-box" marginTop="48px">
                    <Stepper selected={2} />
                </Box>
                <StyledTitle
                    className="screen-title"
                    variant="h4"
                    component="h1"
                    fontSize="24px"
                    fontWeight="bold"
                    sx={{margin: 0}}
                >
                    <Box className="screen-title-text">
                        {t(
                            isFullyAcclaimed
                                ? "reviewScreen.acclamation.title"
                                : "reviewScreen.title"
                        )}
                    </Box>
                    <IconButton
                        buttonClassName="screen-help-button"
                        icon={faCircleQuestion}
                        sx={{fontSize: "unset", lineHeight: "unset", paddingBottom: "2px"}}
                        fontSize="16px"
                        onClick={() => setReviewScreenHelp(true)}
                        ariaLabel={t("a11y.helpAbout", {
                            topic: t("reviewScreen.reviewScreenHelpDialog.title"),
                        })}
                    />
                    <Dialog
                        className="screen-help-dialog review-help-dialog"
                        handleClose={() => setReviewScreenHelp(false)}
                        open={openReviewScreenHelp}
                        title={t(
                            isFullyAcclaimed
                                ? "reviewScreen.acclamation.helpDialog.title"
                                : "reviewScreen.reviewScreenHelpDialog.title"
                        )}
                        ok={t(
                            isFullyAcclaimed
                                ? "reviewScreen.acclamation.helpDialog.ok"
                                : "reviewScreen.reviewScreenHelpDialog.ok"
                        )}
                        variant="info"
                    >
                        {stringToHtml(
                            t(
                                isFullyAcclaimed
                                    ? "reviewScreen.acclamation.helpDialog.content"
                                    : "reviewScreen.reviewScreenHelpDialog.content"
                            )
                        )}
                    </Dialog>
                </StyledTitle>
                {errorMsg && (
                    <WarnBox
                        className="cast-ballot-error"
                        variant="error"
                        announcement={EWarnBoxAnnouncement.ASSERTIVE}
                    >
                        {stringToHtml(errorMsg)}
                    </WarnBox>
                )}
                <Typography
                    className="screen-description"
                    variant="body2"
                    component="div"
                    sx={{color: theme.palette.customGrey.main}}
                >
                    {stringToHtml(
                        isFullyAcclaimed
                            ? t("reviewScreen.acclamation.description")
                            : auditButtonCfg === EVotingPortalAuditButtonCfg.NOT_SHOW ||
                                auditButtonCfg === EVotingPortalAuditButtonCfg.SHOW_IN_HELP
                              ? t("reviewScreen.descriptionNoAudit")
                              : t("reviewScreen.description")
                    )}
                </Typography>
                {reviewSummary ? <SlateBallotCount ballotStyle={ballotStyle} /> : null}
                {reviewSummary ? (
                    <Box
                        className="review-slate-layout"
                        sx={{
                            display: "grid",
                            gridTemplateColumns: {
                                xs: "minmax(0, 1fr)",
                                sm: "minmax(0, 1fr) 265px",
                            },
                            gap: "35px",
                            alignItems: "start",
                        }}
                    >
                        <Box className="review-slate-contests" sx={{minWidth: 0}}>
                            {contestList}
                        </Box>
                        <Box
                            component="aside"
                            className="review-slate-aside"
                            sx={{display: {xs: "none", sm: "block"}}}
                        >
                            <ReviewSelectionSummary
                                summary={reviewSummary}
                                defaultLanguage={defaultLanguageCode}
                            />
                        </Box>
                    </Box>
                ) : (
                    contestList
                )}
                {!isCastingBallot.current && (
                    <ActionButtons
                        ballotStyle={ballotStyle}
                        auditableBallot={auditableBallot}
                        auditButtonCfg={auditButtonCfg}
                        castVoteConfirmModal={castVoteConfirmModal}
                        ballotId={ballotId ?? ""}
                        setErrorMsg={setErrorMsg}
                        isGoldenPolicy={isGoldenPolicy ?? false}
                        isMultiContest={isMultiContest}
                        isDeclineToVote={isDeclineToVote}
                        isBlankBallot={isBlankBallot}
                        isFullyAcclaimed={isFullyAcclaimed}
                        unfilledContests={unfilledContests}
                    />
                )}
            </PageLimit>
        </BallotSlatesProvider>
    )
}

export default ReviewScreen

export async function action({request}: {request: Request}) {
    const data = await request.formData()
    const error = data.get("error")

    if (!error) {
        return redirect("../confirmation")
    }

    return null
}
