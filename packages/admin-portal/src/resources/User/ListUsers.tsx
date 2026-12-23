// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {
    ReactElement,
    useContext,
    useEffect,
    useLayoutEffect,
    useMemo,
    useRef,
    useState,
} from "react"
import {
    DatagridConfigurable,
    List,
    TextField,
    TextInput,
    BooleanField,
    Identifier,
    WrapperField,
    useRefresh,
    useNotify,
    useGetList,
    useGetOne,
    FunctionField,
    Button as ReactAdminButton,
    useRecordContext,
    BooleanInput,
    DateInput,
    useSidebarState,
    useUnselectAll,
    RaRecord,
    PreferencesEditorContext,
    useListContext,
    ReferenceArrayField,
    SingleFieldList,
    useTranslate,
    useStoreContext,
} from "react-admin"
import {faPlus} from "@fortawesome/free-solid-svg-icons"
import {useTenantStore} from "@/providers/TenantContextProvider"
import UploadIcon from "@mui/icons-material/Upload"
import {ListActions} from "@/components/ListActions"
import {
    Box,
    Button,
    Checkbox,
    Chip,
    FormControlLabel,
    Menu,
    MenuItem,
    Skeleton,
    Stack,
    Typography,
} from "@mui/material"
import {ChannelLabel, Dialog, theme} from "@sequentech/ui-essentials"
import {useTranslation} from "react-i18next"
import {Action} from "@/components/ActionButons"
import EditIcon from "@mui/icons-material/Edit"
import MailIcon from "@mui/icons-material/Mail"
import CreditScoreIcon from "@mui/icons-material/CreditScore"
import PasswordIcon from "@mui/icons-material/Password"
import ArticleIcon from "@mui/icons-material/Article"
import DeleteIcon from "@mui/icons-material/Delete"
import VisibilityIcon from "@mui/icons-material/Visibility"
import FilterAlt from "@mui/icons-material/FilterAlt"
import {EditUser} from "./EditUser"
import {AudienceSelection, SendTemplate} from "./SendTemplate"
import {CreateUser} from "./CreateUser"
import {AuthContext} from "@/providers/AuthContextProvider"
import {
    DeleteUserMutation,
    DeleteUsersMutation,
    ExportTenantUsersMutation,
    ExportUsersMutation,
    GetUserProfileConfigurationQuery,
    ImportUsersMutation,
    GenerateVoterInformationLetterMutation,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Support_Material,
    UserProfileAttribute,
} from "@/gql/graphql"
import {DELETE_USER} from "@/queries/DeleteUser"
import {ManualVerificationDialog} from "./ManualVerification"
import {useMutation, useQuery} from "@apollo/client"
import {ATTR_RESET_VALUE, IPermissions} from "@/types/keycloak"
import {isDatafixElectionEvent} from "@/services/Datafix"
import {ResourceListStyles} from "@/components/styles/ResourceListStyles"
import {
    EElectionEventWeightedVotingPolicy,
    ESupportMaterialsPolicy,
    getEffectiveSupportMaterialsPolicy,
    IElectionEventPresentation,
    IRole,
    IUser,
    parseEntityPresentation,
    translate,
} from "@sequentech/ui-core"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {ImportDataDrawer} from "@/components/election-event/import-data/ImportDataDrawer"
import {FormStyles} from "@/components/styles/FormStyles"
import {EXPORT_USERS} from "@/queries/ExportUsers"
import {EXPORT_TENANT_USERS} from "@/queries/ExportTenantUsers"
import {DownloadDocument} from "./DownloadDocument"
import {IMPORT_USERS} from "@/queries/ImportUsers"
import {EBallotIdentity} from "@sequentech/ui-core"
import {useEventPresentation} from "@/hooks/useZonedFormat"
import {ElectoralLogFilters, ElectoralLogList} from "@/components/ElectoralLogList"
import {USER_PROFILE_CONFIGURATION} from "@/queries/GetUserProfileConfiguration"
import {
    getAttributeLabel,
    getTranslationLabel,
    isHiddenAttribute,
    isSecretAttribute,
    getConfiguredSecretAttributeNames,
    userBasicInfo,
} from "@/services/UserService"
import CustomDateField from "./CustomDateField"
import {ListActionsMenu} from "@/components/ListActionsMenu"
import SyncAltIcon from "@mui/icons-material/SyncAlt"
import {ReconciliationWizard} from "@/resources/VoterListSync/ReconciliationWizard"
import EditPassword from "./EditPassword"
import {useDatagridSelectionTheme} from "@/hooks/useDatagridSelectionTheme"
import {styled, ThemeProvider} from "@mui/material/styles"
import {DELETE_USERS} from "@/queries/DeleteUsers"
import {buildUserFilterPayload} from "@/queries/GetUsers"
import {ETasksExecution} from "@/types/tasksExecution"
import {useWidgetStore} from "@/providers/WidgetsContextProvider"
import SelectArea from "@/components/area/SelectArea"
import {WidgetProps} from "@/components/Widget"
import {ResetFilters} from "@/components/ResetFilters"
import {linkedVoterFilters} from "./voterLink"
import {VOTER_ATTR_MESSAGE_CHANNEL} from "@/types/messaging"
import {voterChannel} from "./voterMessaging"
import {ThreeStateDatagridHeader} from "@/components/ThreeStateDatagridHeader"
import {useElectionEventTallyStore} from "@/providers/ElectionEventTallyProvider"
import {UserActionTypes} from "@/components/types"
import {useUsersPermissions} from "./useUsersPermissions"
import {Check, FilterAltOff} from "@mui/icons-material"
import {useLocation, useMatch, useNavigate} from "react-router-dom"
import {getPreferenceKey} from "@/lib/helpers"
import {isEqual} from "lodash"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {GENERATE_VOTER_INFORMATION_LETTER} from "@/queries/VoterInformationLetter"
import {VoterInformationLetterPasswordAccess} from "@/resources/Tasks/VoterInformationLetterPasswordAccess"
import {getVoterInformationLetterPasswordPolicyError} from "./editPasswordError"
import {
    carryVoterColumnSelection,
    multivaluedSource,
    omittedColumns,
    realmVoterColumns,
    voterColumnProfile,
    voterGridKey,
} from "./voterDefaultColumns"
import {GET_AREA_ELECTIONS} from "@/queries/GetAreaElections"
import {
    AUTHORIZED_ELECTION_IDS,
    IAreaElections,
    electionKeysByArea,
    voterAreaIds,
    voterElectionKeys,
    voterElectionsStatus,
} from "./voterElections"

export {AUTHORIZED_ELECTION_IDS}
export const VOTED_CHANNEL = "voted-channel"
export const DISABLE_COMMENT = "disable-comment"
export const SUPPORT_MATERIALS_ACKNOWLEDGED = "support-materials-acknowledged"
export const VOTE_WEIGHT = "vote-weight"
/** The voter's embassy or Post, which their area is named after. */
const POST_ATTRIBUTE = "embassy"

/**
 * "BANGKOK PE (Bangkok PCG)": the voter's area with the embassy or Post enrolling compares,
 * so the Approvals comparison and this list name the same place the same way.
 */
export const areaWithPost = (record: IUser): string => {
    const area = record?.area?.name ?? ""
    const value = record?.attributes?.[POST_ATTRIBUTE]
    const post = String((Array.isArray(value) ? value[0] : value) ?? "").trim()
    return post && post !== area ? `${area} (${post})` : area
}

const DataGridContainerStyle = styled(DatagridConfigurable, {
    shouldForwardProp: (prop) => prop !== "isOpenSideBar", // Prevent `isOpenSideBar` from being passed to the DOM
})<{isOpenSideBar?: boolean}>`
    @media (min-width: ${({theme}) => theme.breakpoints.values.md}px) {
        overflow-x: auto;
        width: 100%;
        ${({isOpenSideBar}) =>
            `max-width: ${isOpenSideBar ? "calc(100vw - 355px)" : "calc(100vw - 108px)"};`}
        &  > div:first-of-type {
            position: absolute;
            width: 100%;
        }
    }
`

const StyledChip = styled(Chip)`
    margin: 4px;
`

const StyledNull = styled("div")`
    display: block;
    padding-left: 18px;
`

const SelectionAwareListActions: React.FC<React.ComponentProps<typeof ListActions>> = (props) => {
    const {selectedIds} = useListContext()
    // Keep the toolbar space and mounted dialogs while bulk actions replace it.
    return (
        <Box sx={{visibility: selectedIds.length ? "hidden" : "visible"}}>
            <ListActions {...props} />
        </Box>
    )
}

interface LinkedVoterFilterProps {
    username?: string | null
    onHandled?: () => void
}

/** Filters the list to the voter a link named, once per voter. */
const LinkedVoterFilter: React.FC<LinkedVoterFilterProps> = ({username, onHandled}) => {
    const {setFilters} = useListContext()
    const applied = useRef<string | null>(null)
    useEffect(() => {
        if (!username || applied.current === username) {
            return
        }
        applied.current = username
        const {filter, displayedFilters} = linkedVoterFilters(username)
        setFilters(filter, displayedFilters)
        onHandled?.()
    }, [username, setFilters, onHandled])
    return null
}

export interface ListUsersProps {
    aside?: ReactElement
    electionEventId?: string
    electionId?: string
    /**
     * The election's `authorized-election-ids` value (external_id or id). When
     * set, the list shows only voters eligible for that election, and starts
     * on enabled voters to match the dashboard's Eligible Voters count.
     */
    authorizedElectionAlias?: string
    /** The username of the voter a link asked to show. */
    linkedVoter?: string | null
    /** Called once the list shows the linked voter. */
    onLinkedVoterHandled?: () => void
}

export const ListUsers: React.FC<ListUsersProps> = ({
    aside,
    electionEventId,
    electionId,
    authorizedElectionAlias,
    linkedVoter,
    onLinkedVoterHandled,
}) => {
    const privacyPresentation = useEventPresentation(electionEventId)
    const {t, i18n} = useTranslation()
    const adminTranslate = useTranslate()
    const selectionTheme = useDatagridSelectionTheme()
    const [tenantId] = useTenantStore()
    // The Voted Channel attribute can only ever be written by the Datafix
    // integration, so the column and filter are gated on the event being
    // configured for it. The event record is not otherwise in scope here.
    const {data: electionEventRecord} = useGetOne<Sequent_Backend_Election_Event>(
        "sequent_backend_election_event",
        {id: electionEventId, meta: {tenant_id: tenantId}},
        {enabled: Boolean(electionEventId && tenantId)}
    )
    const isDatafixEvent = isDatafixElectionEvent(electionEventRecord)
    const isSupportMaterialsMandatory =
        getEffectiveSupportMaterialsPolicy(electionEventRecord?.presentation?.materials) ===
        ESupportMaterialsPolicy.MANDATORY_FOR_VOTING

    // A voter has "viewed" Support Materials only once they've acknowledged
    // every currently visible material for this Election Event, so the
    // Voters list column/filter needs the full current set to compare
    // against each voter's attributes['support-materials-acknowledged'].
    const {data: supportMaterialsList} = useGetList<Sequent_Backend_Support_Material>(
        "sequent_backend_support_material",
        {
            pagination: {page: 1, perPage: 9999},
            filter: {
                tenant_id: tenantId,
                election_event_id: electionEventId,
                is_hidden: false,
            },
        },
        {enabled: Boolean(electionEventId && tenantId && isSupportMaterialsMandatory)}
    )
    const requiredSupportMaterialDocumentIds = useMemo(
        () =>
            (supportMaterialsList ?? [])
                .map((material) => material.document_id)
                .filter((documentId): documentId is string => Boolean(documentId)),
        [supportMaterialsList]
    )
    const {globalSettings} = useContext(SettingsContext)
    const [isOpenSidebar] = useSidebarState()
    const location = useLocation()
    const preferenceStore = useStoreContext()
    const navigate = useNavigate()
    const editRoute = useMatch("/user/:id")
    const routeUserId = !electionEventId ? editRoute?.params.id : undefined
    const aliasRenderer = useAliasRenderer()

    const [open, setOpen] = useState(false)
    const [openExport, setOpenExport] = useState(false)
    const [includeSecretAttributes, setIncludeSecretAttributes] = useState(false)
    const [exporting, setExporting] = useState(false)
    const [userType, setUserType] = useState<string | null>(null)
    const [exportDocumentId, setExportDocumentId] = useState<string | undefined>()
    const [openNew, setOpenNew] = useState(false)
    const [audienceSelection, setAudienceSelection] = useState<AudienceSelection>(
        AudienceSelection.SELECTED
    )
    const [addWidget, setWidgetTaskId, updateWidgetFail] = useWidgetStore()
    const [openUsersLogsModal, setOpenUsersLogsModal] = React.useState(false)
    const [openSendTemplate, setOpenSendTemplate] = React.useState(false)
    const [openDeleteModal, setOpenDeleteModal] = React.useState(false)
    const [openManualVerificationModal, setOpenManualVerificationModal] = React.useState(false)
    const [openDeleteBulkModal, setOpenDeleteBulkModal] = React.useState(false)
    const [deletingBulk, setDeletingBulk] = useState(false)
    const [openEditPassword, setOpenEditPassword] = React.useState(false)
    const [openVoterInformationLetter, setOpenVoterInformationLetter] = useState(false)
    const [voterInformationLetterPassword, setVoterInformationLetterPassword] = useState<string>()
    const [generatingVoterInformationLetter, setGeneratingVoterInformationLetter] = useState(false)
    const [selectedIds, setSelectedIds] = useState<Identifier[]>([])
    const filterValuesRef = useRef<Record<string, any>>({})
    // What the pending bulk delete will actually act on. `selectAll` means
    // every voter matching the active filters, which only the server can
    // enumerate -- the browser holds one page.
    const [deleteScope, setDeleteScope] = useState<{
        selectedCount: number
        matchingCount: number
    }>({selectedCount: 0, matchingCount: 0})
    const [deleteId, setDeleteId] = useState<string | undefined>()
    const [openDrawer, setOpenDrawer] = useState<boolean>(false)
    const [openImportDrawer, setOpenImportDrawer] = useState<boolean>(false)
    const [openReconciliationWizard, setOpenReconciliationWizard] = useState<boolean>(false)
    const [recordIds, setRecordIds] = useState<Array<Identifier>>([])
    const [userRecord, setUserRecord] = useState<RaRecord<Identifier> | undefined>()
    const authContext = useContext(AuthContext)
    const refresh = useRefresh()
    const unselectAll = useUnselectAll("user")
    const [deleteUser] = useMutation<DeleteUserMutation>(DELETE_USER)
    const [deleteUsers] = useMutation<DeleteUsersMutation>(DELETE_USERS)
    const [exportUsers] = useMutation<ExportUsersMutation>(EXPORT_USERS)
    const [generateVoterInformationLetter] = useMutation<GenerateVoterInformationLetterMutation>(
        GENERATE_VOTER_INFORMATION_LETTER,
        {
            fetchPolicy: "no-cache",
            context: {headers: {"x-hasura-role": IPermissions.VOTER_INFORMATION_LETTER}},
        }
    )
    const PHONE_NUMBER_USER_ATTRIBUTE = "sequent.read-only.mobile-number"

    const {data: userProfileConfiguration} = useQuery<GetUserProfileConfigurationQuery>(
        USER_PROFILE_CONFIGURATION,
        {
            variables: {
                tenantId: tenantId,
                electionEventId: electionEventId,
            },
        }
    )
    // Keep the existing list/filter consumers on their current attributes-only
    // shape while create/edit also receives the new group metadata.
    const userAttributes = useMemo(
        () =>
            userProfileConfiguration
                ? {
                      get_user_profile_attributes:
                          userProfileConfiguration.get_user_profile_configuration.attributes,
                  }
                : undefined,
        [userProfileConfiguration]
    )
    const userAttributeGroups =
        userProfileConfiguration?.get_user_profile_configuration.groups ?? []

    const secretAttributeNames = useMemo(
        () => getConfiguredSecretAttributeNames(userAttributes?.get_user_profile_attributes),
        [userAttributes]
    )

    const visibleUserAttributes = useMemo(() => {
        // Attributes hidden from the voter-facing forms are also kept out of
        // the admin columns, filters, and forms. Username is the exception: it
        // remains visible to administrators as Keycloak's built-in identifier.
        const attributes = userAttributes?.get_user_profile_attributes?.filter(
            (attribute) => !isHiddenAttribute(attribute)
        )
        if (!attributes || !electionEventId) {
            return attributes
        }

        const weightedVotingPolicy = parseEntityPresentation<IElectionEventPresentation>(
            electionEventRecord?.presentation
        )?.weighted_voting_policy

        return weightedVotingPolicy === EElectionEventWeightedVotingPolicy.VOTERS_WEIGHTED_VOTING
            ? attributes
            : attributes.filter((attribute) => attribute.name !== VOTE_WEIGHT)
    }, [electionEventId, electionEventRecord?.presentation, userAttributes])

    // Only an election event's Voters tab. The realm's user profile decides
    // first: attributes annotated `voterListColumn: default` (sequentech/meta#15619).
    // Without any, the deployment's opt-in setting (sequentech/meta#15530), else
    // the table's own defaults.
    const voterColumns = useMemo(
        () =>
            realmVoterColumns(visibleUserAttributes, Boolean(electionEventId)) ??
            voterColumnProfile(globalSettings.VOTER_COLUMNS_PROFILE, Boolean(electionEventId)),
        [visibleUserAttributes, electionEventId, globalSettings.VOTER_COLUMNS_PROFILE]
    )
    const votersPreferenceKey = getPreferenceKey(location.pathname, "voters")
    // The grid's own key under a profile (see voterDefaultColumns). The
    // operator's own selection is carried over in a layout effect, and the grid
    // and its column chooser mount only after that, so they never read the
    // profile's key before it holds the selection.
    const votersGridKey = voterGridKey(votersPreferenceKey, voterColumns)
    const [carriedTo, setCarriedTo] = useState<string | undefined>(undefined)
    useLayoutEffect(() => {
        carryVoterColumnSelection(preferenceStore, votersPreferenceKey, voterColumns)
        setCarriedTo(votersGridKey)
    }, [preferenceStore, votersPreferenceKey, voterColumns, votersGridKey])
    // On the Voters tab, wait for the user profile: it decides the grid's key.
    const votersGridReady =
        (!electionEventId || visibleUserAttributes !== undefined) &&
        (!voterColumns || carriedTo === votersGridKey)

    const Filters = useMemo(() => {
        let filters: ReactElement[] = []
        if (visibleUserAttributes) {
            filters = visibleUserAttributes
                // Has its own dedicated boolean column/handling, not a generic
                // text filter.
                .filter(
                    (attr) =>
                        !isSecretAttribute(attr) && attr.name !== SUPPORT_MATERIALS_ACKNOWLEDGED
                )
                .map((attr) => {
                    //covert to valid source string (if attr name is for example sequent.read-only.mobile-number)
                    const source = attr.name?.replaceAll(".", "%")
                    if (attr.annotations?.inputType === "html5-date") {
                        return (
                            <DateInput
                                key={attr.name}
                                source={`attributes.${attr.name}`}
                                label={getTranslationLabel(attr.name, attr.display_name, t)}
                            />
                        )
                    }
                    return (
                        <TextInput
                            key={attr.name}
                            source={
                                userBasicInfo.includes(`${attr.name}`)
                                    ? `${attr.name}.IsLike`
                                    : `attributes.${source}`
                            }
                            label={getTranslationLabel(attr.name, attr.display_name, t)}
                        />
                    )
                })
            filters.push(<BooleanInput key="enabled" source={"enabled"} />)
            filters.push(<BooleanInput key="email_verified" source={"email_verified"} />)
            if (electionEventId) {
                filters.push(
                    <SelectArea
                        tenantId={tenantId}
                        electionEventId={electionEventId}
                        source="attributes.area-id"
                        label={String(t("usersAndRolesScreen.users.fields.area"))}
                    />
                )
            }
            if (electionEventId) {
                filters.push(
                    <BooleanInput
                        key="has_voted"
                        source={"has_voted"}
                        label={String(t("usersAndRolesScreen.users.fields.has_voted"))}
                    />
                )
                if (isDatafixEvent) {
                    filters.push(
                        <TextInput
                            key={VOTED_CHANNEL}
                            source={`attributes.${VOTED_CHANNEL}`}
                            label={String(t("usersAndRolesScreen.users.fields.voted-channel"))}
                        />
                    )
                }
            }
        }
        return filters
    }, [visibleUserAttributes, isDatafixEvent])

    const [exportTenantUsers] = useMutation<ExportTenantUsersMutation>(EXPORT_TENANT_USERS, {
        context: {
            headers: {
                "x-hasura-role": IPermissions.USER_READ,
            },
        },
    })

    const notify = useNotify()
    const {data: rolesList} = useGetList<IRole & {id: string}>("role", {
        pagination: {page: 1, perPage: 9999},
        sort: {field: "last_updated_at", order: "DESC"},
        filter: {
            tenant_id: tenantId,
        },
    })

    /**
     * Permissions
     */
    const {
        canImportUsers,
        canCreateVoters,
        canEditVoters,
        canReadVoterSecretAttributes,
        canEditVotersEmailTlf,
        canDeleteVoters,
        canImportVoters,
        canExportVoters,
        canManuallyVerify,
        canChangePassword,
        canGenerateVoterInformationLetter,
        showVotersColumns,
        showVotersFilters,
        showVotersLogs,
        canSendTemplates,
        showVoterListSync,
    } = useUsersPermissions(electionEventId)
    /**
     * Permissions
     */

    const {data: routeUsers} = useGetList(
        "user",
        {
            pagination: {page: 1, perPage: 1},
            sort: {field: "id", order: "ASC"},
            filter: {tenant_id: tenantId, user_ids: [routeUserId]},
        },
        {enabled: Boolean(routeUserId && tenantId && canEditVoters)}
    )

    useEffect(() => {
        const requestedUser = routeUsers?.find((user) => user.id === routeUserId)
        if (!requestedUser || !canEditVoters) return
        setUserRecord(requestedUser)
        setRecordIds([requestedUser.id])
        setOpen(true)
    }, [routeUserId, routeUsers, canEditVoters])

    const handleClose = () => {
        setRecordIds([])
        setOpenUsersLogsModal(false)
        setOpenSendTemplate(false)
        setOpenDeleteModal(false)
        setOpenManualVerificationModal(false)
        setOpenVoterInformationLetter(false)
        setVoterInformationLetterPassword(undefined)
        setOpenDeleteBulkModal(false)
        setOpenDrawer(false)
        setOpenNew(false)
        setOpen(false)
        unselectAll()
        if (routeUserId) navigate("/user")
    }

    const editAction = (id: Identifier) => {
        setOpen(true)
        setOpenNew(false)
        setOpenDeleteModal(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenSendTemplate(false)
        setRecordIds([id as string])
    }

    const sendTemplateForIdAction = (id: Identifier) => {
        sendTemplateAction([id])
    }

    const sendTemplateAction = (
        ids: Array<Identifier>,
        audienceSelection = AudienceSelection.SELECTED
    ) => {
        setOpen(false)
        setOpenNew(false)
        setOpenDeleteModal(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenSendTemplate(true)
        setAudienceSelection(audienceSelection)
        setRecordIds(ids)
    }

    const deleteAction = (id: Identifier) => {
        if (!electionEventId && authContext.userId === id) {
            return
        }
        setOpen(false)
        setOpenNew(false)
        setOpenSendTemplate(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenDeleteModal(true)
        setDeleteId(id as string)
    }

    const manualVerificationAction = (id: Identifier) => {
        if (!electionEventId && authContext.userId === id) {
            return
        }

        setOpen(false)
        setOpenNew(false)
        setOpenSendTemplate(false)
        setOpenManualVerificationModal(true)
        setOpenDeleteBulkModal(false)
        setOpenDeleteModal(false)
        setRecordIds([id])
    }

    const editPasswordAction = (id: Identifier) => {
        setOpen(false)
        setOpenNew(false)
        setOpenSendTemplate(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenDeleteModal(false)
        setOpenEditPassword(true)
        setRecordIds([id as string])
    }

    const voterInformationLetterAction = (id: Identifier) => {
        if (!electionEventId) {
            return
        }
        setOpen(false)
        setOpenNew(false)
        setOpenSendTemplate(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenDeleteModal(false)
        setOpenEditPassword(false)
        setRecordIds([id])
        setVoterInformationLetterPassword(undefined)
        setOpenVoterInformationLetter(true)
    }

    const confirmVoterInformationLetter = async () => {
        const voterId = recordIds[0]
        if (!electionEventId || !voterId) {
            return
        }

        setGeneratingVoterInformationLetter(true)
        try {
            const {data} = await generateVoterInformationLetter({
                variables: {
                    electionEventId,
                    voterId: String(voterId),
                },
            })
            const taskId = data?.generate_voter_information_letter?.task_execution?.id
            const pdfPassword = data?.generate_voter_information_letter?.pdf_password
            if (!taskId || !pdfPassword) {
                throw new Error("Voter Information Letter access data was not returned")
            }

            const widget = addWidget(ETasksExecution.VOTER_INFORMATION_LETTER, false)
            setWidgetTaskId(widget.identifier, taskId)
            notify(t("usersAndRolesScreen.voters.voterInformationLetter.generationStarted"), {
                type: "success",
            })
            setOpenVoterInformationLetter(false)
            setRecordIds([])
            setVoterInformationLetterPassword(pdfPassword)
        } catch (error: unknown) {
            const passwordPolicyError = getVoterInformationLetterPasswordPolicyError(error)
            const notificationKey = passwordPolicyError
                ? {
                      notConfigured:
                          "usersAndRolesScreen.voters.voterInformationLetter.policyNotConfigured",
                      minimumLengthMissing:
                          "usersAndRolesScreen.voters.voterInformationLetter.policyMinimumLengthMissing",
                      characterClassMissing:
                          "usersAndRolesScreen.voters.voterInformationLetter.policyCharacterClassMissing",
                  }[passwordPolicyError]
                : "usersAndRolesScreen.voters.voterInformationLetter.generationError"
            notify(t(notificationKey), {type: "error"})
            setOpenVoterInformationLetter(false)
        } finally {
            setGeneratingVoterInformationLetter(false)
        }
    }

    const confirmDeleteAction = async () => {
        const resource = electionEventId ? "voters" : "users"
        try {
            const {errors} = await deleteUser({
                variables: {tenantId, electionEventId, userId: deleteId},
            })
            if (errors?.length) throw new Error(errors[0].message)
            notify(t(`usersAndRolesScreen.${resource}.notifications.deleteSuccess`), {
                type: "success",
            })
            setDeleteId(undefined)
            refresh()
        } catch {
            notify(t(`usersAndRolesScreen.${resource}.notifications.deleteError`), {
                type: "error",
            })
        }
    }

    const showUsersLogsModal = (id: Identifier) => {
        if (!electionEventId) {
            return
        }
        setOpen(false)
        setOpenNew(false)
        setOpenSendTemplate(false)
        setOpenManualVerificationModal(false)
        setOpenDeleteBulkModal(false)
        setOpenDeleteModal(false)
        setOpenUsersLogsModal(true)
        setRecordIds([id])
    }

    const actionsConfig: Record<string, any> = {
        [UserActionTypes.COMMUNICATION]: {
            icon: <MailIcon />,
            action: sendTemplateForIdAction,
            showAction: () => canSendTemplates,
            label: t(`sendCommunication.send`),
        },
        [UserActionTypes.EDIT]: {
            icon: <EditIcon className="edit-voter-icon" />,
            action: editAction,
            showAction: () => canEditVoters || canEditVotersEmailTlf,
            label: t(`common.label.edit`),
            saveRecordAction: setUserRecord,
        },
        [UserActionTypes.DELETE]: {
            icon: <DeleteIcon className="delete-voter-icon" />,
            action: deleteAction,
            showAction: () => canDeleteVoters,
            label: t(`common.label.delete`),
            className: "delete-voter-icon",
        },
        [UserActionTypes.MANUAL_VERIFICATION]: {
            icon: <CreditScoreIcon />,
            action: manualVerificationAction,
            showAction: () => Boolean(electionEventId) && canManuallyVerify,
            label: t(`usersAndRolesScreen.voters.manualVerification.label`),
            saveRecordAction: setUserRecord,
        },
        [UserActionTypes.VOTER_INFORMATION_LETTER]: {
            icon: <ArticleIcon />,
            action: voterInformationLetterAction,
            showAction: () => canGenerateVoterInformationLetter,
            label: t("usersAndRolesScreen.voters.voterInformationLetter.label"),
        },
        [UserActionTypes.PASSWORD]: {
            icon: <PasswordIcon />,
            action: editPasswordAction,
            showAction: () => canChangePassword,
            label: t(`usersAndRolesScreen.editPassword.label`),
        },
        [UserActionTypes.LOGS]: {
            icon: <VisibilityIcon />,
            action: showUsersLogsModal,
            showAction: () => showVotersLogs,
            label: t(`usersAndRolesScreen.voters.logs.label`),
        },
    }
    const actionByUserType: Record<string, any[]> = {
        user: [
            UserActionTypes.COMMUNICATION,
            UserActionTypes.EDIT,
            UserActionTypes.DELETE,
            UserActionTypes.PASSWORD,
        ],
        voter: [
            UserActionTypes.COMMUNICATION,
            UserActionTypes.EDIT,
            UserActionTypes.DELETE,
            UserActionTypes.MANUAL_VERIFICATION,
            UserActionTypes.VOTER_INFORMATION_LETTER,
            UserActionTypes.PASSWORD,
            UserActionTypes.LOGS,
        ],
    }

    function getActionsForUserType(userType: string): Action[] {
        const actionsByUserType: string[] = actionByUserType[userType] || []
        const actions: Action[] = actionsByUserType.map((actionType) => actionsConfig[actionType])
        return actions
    }

    const actions = useMemo(() => {
        const userType = electionEventId ? "voter" : "user"
        return getActionsForUserType(userType)
    }, [electionEventId])

    async function confirmDeleteBulkAction(selectAll: boolean) {
        const scopeKey = electionEventId ? "voters" : "users"
        setDeletingBulk(true)
        // Voter deletion runs as a tracked task so a long run, or a partial
        // failure part-way through, is visible instead of silently timing out.
        const widget = electionEventId
            ? addWidget(ETasksExecution.DELETE_VOTERS, undefined)
            : undefined

        const failed = () => {
            if (widget) {
                updateWidgetFail(widget.identifier)
            }
            notify(t(`usersAndRolesScreen.${scopeKey}.notifications.deleteError`), {
                type: "error",
            })
        }

        try {
            // Exactly the filters the list is showing, built by the list's own
            // builder from the same merged filter object the dataProvider gets.
            // Precedence matches ra-core's useListController, which spreads the
            // permanent `filter` prop last; reversing it would resolve a
            // different set than the one on screen.
            const listFilters = selectAll
                ? buildUserFilterPayload({
                      ...filterValuesRef.current,
                      ...myFilters,
                      ...permanentFilters,
                  })
                : undefined

            const {data, errors} = await deleteUsers({
                variables: {
                    tenantId: tenantId,
                    electionEventId: electionEventId,
                    electionId: electionId,
                    usersId: selectAll ? undefined : selectedIds,
                    selectAll,
                    ...(listFilters ?? {}),
                },
            })

            if (errors || data?.delete_users?.error_msg) {
                failed()
                return
            }

            const taskId = data?.delete_users?.task_execution?.id
            if (widget) {
                taskId
                    ? setWidgetTaskId(widget.identifier, taskId)
                    : updateWidgetFail(widget.identifier)
            }

            notify(t(`usersAndRolesScreen.${scopeKey}.notifications.multipleDeleteSuccess`), {
                type: "success",
            })

            refresh()
        } catch (error) {
            // useMutation has no onError here, so Apollo rethrows.
            failed()
        } finally {
            setDeletingBulk(false)
        }
    }

    function BulkActions() {
        const {total, filterValues, selectedIds: listSelectedIds} = useListContext()
        // Kept in a ref so confirmDeleteBulkAction, which lives outside the
        // List context, sends the filters that were active when the operator
        // opened the dialog.
        filterValuesRef.current = filterValues ?? {}
        return (
            <>
                {canSendTemplates && (
                    <Button
                        variant="actionbar"
                        key="send-notification"
                        onClick={() => {
                            sendTemplateAction(listSelectedIds ?? [], AudienceSelection.SELECTED)
                        }}
                    >
                        <ResourceListStyles.MailIcon />
                        {t(`sendCommunication.send`)}
                    </Button>
                )}

                {canDeleteVoters && (
                    <Button
                        variant="actionbar"
                        onClick={() => {
                            const ids: Identifier[] = listSelectedIds ?? []
                            setSelectedIds(ids)
                            // Both counts are offered to the operator; nothing
                            // is inferred from the selection. The header
                            // checkbox only ever selects the loaded page, so
                            // guessing intent from it would silently escalate a
                            // page-sized delete into an event-sized one.
                            setDeleteScope({
                                selectedCount: ids.length,
                                matchingCount: total ?? ids.length,
                            })
                            setOpenDeleteBulkModal(true)
                        }}
                    >
                        <ResourceListStyles.DeleteIcon />
                        {t("common.label.delete")}
                    </Button>
                )}
            </>
        )
    }

    const handleImport = () => {
        setOpenImportDrawer(true)
    }

    const handleExport = () => {
        setExporting(false)
        setExportDocumentId(undefined)
        setIncludeSecretAttributes(false)
        setOpenExport(true)
    }

    const confirmExportAction = async () => {
        let currWidget: WidgetProps | undefined
        try {
            setExportDocumentId(undefined)
            setExporting(true)

            if (electionEventId) {
                currWidget = addWidget(ETasksExecution.EXPORT_VOTERS, true)
                const {data: exportUsersData, errors} = await exportUsers({
                    variables: {
                        tenantId,
                        electionEventId,
                        electionId,
                        includeSecretAttributes,
                    },
                })
                if (errors || !exportUsersData) {
                    setExporting(false)
                    setOpenExport(false)
                    updateWidgetFail(currWidget.identifier)
                    return
                }
                const task_id = exportUsersData?.export_users?.task_execution?.id
                task_id
                    ? setWidgetTaskId(currWidget.identifier, task_id)
                    : updateWidgetFail(currWidget.identifier)
                setExporting(false)
                setOpenExport(false)
            } else {
                const {data: exportUsersData, errors} = await exportTenantUsers({
                    variables: {tenantId},
                })

                if (errors || !exportUsersData) {
                    setExporting(false)
                    setOpenExport(false)
                    notify(t(`usersAndRolesScreen.${"users"}.notifications.exportError`), {
                        type: "error",
                    })
                    return
                }
                let documentId = exportUsersData.export_tenant_users?.document_id
                setExportDocumentId(documentId)
            }
        } catch (err) {
            console.log(err)
            currWidget && updateWidgetFail(currWidget.identifier)
        }
    }

    const Empty = () => (
        <ResourceListStyles.EmptyBox>
            <Typography variant="h4" paragraph>
                {t(
                    electionEventId
                        ? "usersAndRolesScreen.voters.emptyHeader"
                        : "common.label.noResult"
                )}
            </Typography>
            {canCreateVoters ? (
                <>
                    <Typography variant="body1" paragraph>
                        {t("common.resources.noResult.askCreate")}
                    </Typography>
                    <ResourceListStyles.EmptyButtonList className="voter-add-button">
                        <Button onClick={() => setOpenNew(true)}>
                            <ResourceListStyles.CreateIcon icon={faPlus as any} />
                            {t(
                                `usersAndRolesScreen.${
                                    electionEventId ? "voters" : "users"
                                }.create.subtitle`
                            )}
                        </Button>
                        <ReactAdminButton
                            onClick={handleImport}
                            label={String(t("common.label.import"))}
                        >
                            <UploadIcon />
                        </ReactAdminButton>
                    </ResourceListStyles.EmptyButtonList>
                </>
            ) : null}
        </ResourceListStyles.EmptyBox>
    )

    const electionEvent = useRecordContext<Sequent_Backend_Election_Event>()
    const [importUsers] = useMutation<ImportUsersMutation>(IMPORT_USERS)

    /**
     * added custom filter actions menu
     */
    const buttonRef = useRef<HTMLButtonElement>(null)

    // state
    const [listActions, setListActions] = useState<ReactElement[]>([
        canSendTemplates ? (
            <Button
                key="send-notification"
                onClick={() => {
                    sendTemplateAction([], AudienceSelection.ALL_USERS)
                }}
            >
                <ResourceListStyles.MailIcon />
                {t("sendCommunication.send")}
            </Button>
        ) : (
            <></>
        ),
    ])
    const [anchorEl, setAnchorEl] = useState<null | HTMLElement>(null)
    const [openCustomMenu, setOpenCustomMenu] = useState(false)
    const {customFilter} = useElectionEventTallyStore()
    const [myFilters, setMyFilters] = useState({})
    const [hasCustomFilter, setHasCustomFilter] = useState<boolean>(false)
    const [selectedCustomItemMenu, setSelectedCustomItemMenu] = useState<number | null>(null)

    // functions
    const handleClickCustomMenu = (event: React.MouseEvent<HTMLElement>) => {
        setAnchorEl(event.currentTarget)
        setOpenCustomMenu(true)
    }

    const handleCloseCustomMenu = () => {
        setAnchorEl(null)
        setOpenCustomMenu(false)
    }

    const handleApplyCustomMenu = (filter: object | null | undefined, index: number | null) => {
        if (filter) {
            setMyFilters((prev: any) => ({...filter}))
            setHasCustomFilter(true)
        } else {
            setMyFilters({})
            setHasCustomFilter(false)
        }
        setSelectedCustomItemMenu(index)

        setAnchorEl(null)
        setOpenCustomMenu(false)
    }

    // effect

    useEffect(() => {
        setMyFilters(customFilter)
        setHasCustomFilter(false)
    }, [customFilter])

    const permanentFilters = {
        tenant_id: tenantId,
        election_event_id: electionEventId,
        election_id: electionId,
        ...(authorizedElectionAlias ? {authorized_to_election_alias: authorizedElectionAlias} : {}),
    }

    useEffect(() => {
        if (electionEvent) {
            let customFilters = electionEvent?.presentation?.custom_filters || []
            if (customFilters.length > 0) {
                customFilters = [...customFilters]
                setListActions((prev: ReactElement[]) => {
                    // prevent double adding the button
                    const customFilterExists = prev.some(
                        (action) => action.key === "custom-filters"
                    )
                    // if it's not in the list of actions, add it
                    if (!customFilterExists) {
                        return [
                            ...prev,
                            <Button
                                ref={buttonRef}
                                disableElevation
                                key="custom-filters"
                                aria-controls={openCustomMenu ? "basic-menu" : undefined}
                                aria-haspopup="true"
                                aria-expanded={openCustomMenu ? "true" : undefined}
                                variant="contained"
                                onClick={(e) => {
                                    handleClickCustomMenu(e)
                                    buttonRef.current?.blur()
                                }}
                                style={{
                                    backgroundColor: hasCustomFilter ? "#0F054C" : "#FFFFFF",
                                    color: hasCustomFilter ? "#FFFFFF" : "#0F054C",
                                }}
                            >
                                {hasCustomFilter ? (
                                    <FilterAlt sx={{mr: 1}} />
                                ) : (
                                    <FilterAltOff sx={{mr: 1}} />
                                )}
                                {t("common.label.filter")}
                            </Button>,
                        ]
                    }
                    return prev
                })
            }
        }
    }, [electionEvent])

    // Force update when hasCustomFilter changes
    useEffect(() => {
        setListActions((prev: ReactElement[]) => {
            return prev.map((action) => {
                if (action.key === "custom-filters") {
                    return (
                        <Button
                            ref={buttonRef}
                            disableElevation
                            key="custom-filters"
                            aria-controls={openCustomMenu ? "basic-menu" : undefined}
                            aria-haspopup="true"
                            aria-expanded={openCustomMenu ? "true" : undefined}
                            variant="contained"
                            onClick={(e) => {
                                handleClickCustomMenu(e)
                                buttonRef.current?.blur()
                            }}
                            style={{
                                backgroundColor: hasCustomFilter ? "#0F054C" : "#FFFFFF",
                                color: hasCustomFilter ? "#FFFFFF" : "#0F054C",
                            }}
                        >
                            {hasCustomFilter ? (
                                <FilterAlt sx={{mr: 1}} />
                            ) : (
                                <FilterAltOff sx={{mr: 1}} />
                            )}
                            {t("common.label.filter")}
                        </Button>
                    )
                }
                return action
            })
        })
    }, [hasCustomFilter])

    // Direct DOM manipulation for background color
    useEffect(() => {
        if (buttonRef.current) {
            buttonRef.current.style.backgroundColor = hasCustomFilter ? "#0F054C" : "#FFFFFF"
            buttonRef.current.style.color = hasCustomFilter ? "#FFFFFF" : "#0F054C"
        }
    }, [hasCustomFilter, theme.palette.primary])

    const resetMenuItem = () => {
        // renders the reset custom menu item
        return (
            <MenuItem key="reset-menu-item" onClick={() => handleApplyCustomMenu(null, null)}>
                <Stack direction="row" alignItems="center">
                    <span style={{width: "32px"}} />
                    <span>{t("electionEventScreen.common.reset")} </span>
                </Stack>
            </MenuItem>
        )
    }
    /**
     * END added custom filter actions menu
     */

    const renderMenuItems = () => {
        let customFiltersList = []
        let customFilters = electionEvent?.presentation?.custom_filters || []
        if (customFilters.length > 0) {
            // build the list of available filters
            customFiltersList = customFilters.map((item: any, index: number) => {
                const {label, filter} = item
                return (
                    <MenuItem
                        key={`custom-filter-${index}`}
                        onClick={() => handleApplyCustomMenu(filter, index + 1)}
                    >
                        <Stack direction="row" alignItems="center">
                            <span style={{width: "32px"}}>
                                {selectedCustomItemMenu && selectedCustomItemMenu === index + 1 ? (
                                    <Check sx={{mr: 1}} />
                                ) : null}
                            </span>
                            <span>
                                {translate(
                                    label.i18n,
                                    i18n.language.split("-")[0],
                                    i18n.language.split("-")[0]
                                ) || t(label.name)}
                            </span>
                        </Stack>
                    </MenuItem>
                )
            })
        }
        return [resetMenuItem(), ...customFiltersList]
    }

    const handleImportVoters = async (documentId: string, sha256: string) => {
        setOpenImportDrawer(false)
        const currWidget = addWidget(ETasksExecution.IMPORT_USERS, undefined)
        try {
            let {data, errors} = await importUsers({
                variables: {
                    tenantId,
                    documentId,
                    electionEventId: electionEventId || undefined,
                    sha256,
                },
            })
            const task_id = data?.import_users?.task_execution.id
            setWidgetTaskId(currWidget.identifier, task_id)

            refresh()

            if (errors) {
                updateWidgetFail(currWidget.identifier)
                notify(t("electionEventScreen.import.importVotersError"), {type: "error"})
            }
        } catch (err) {
            console.log(`Tenant ID: ${tenantId}`)
            console.log(`Document ID: ${documentId}`)
            console.log(`Election Event ID: ${electionEvent?.id}`)
            console.log(``)
            console.log(`Error importing voters: ${err}`)
            updateWidgetFail(currWidget.identifier)
            notify(t("electionEventScreen.import.importVotersError"), {type: "error"})
        }
    }

    // Datafix voter edits are handled asynchronously by a task; show a progress
    // widget for it. Non-Datafix edits return no task, so this is not called.
    const handleEditUserTask = (taskExecutionId: string) => {
        const currWidget = addWidget(ETasksExecution.EDIT_USER, undefined)
        setWidgetTaskId(currWidget.identifier, taskExecutionId, refresh)
    }

    const listFields = useMemo(() => {
        const basicInfoFields: UserProfileAttribute[] = []
        const attributesFields: UserProfileAttribute[] = []
        const attributeNames: string[] = []

        visibleUserAttributes?.forEach((attr) => {
            if (attr.name && userBasicInfo.includes(attr.name)) {
                basicInfoFields.push(attr)
            } else if (
                attr.name === SUPPORT_MATERIALS_ACKNOWLEDGED ||
                (electionEventId && attr.name === VOTER_ATTR_MESSAGE_CHANNEL)
            ) {
                // These have dedicated columns instead of generic attribute fields.
            } else {
                if (attr.name) {
                    attributeNames.push(attr.name)
                }
                attributesFields.push(attr)
            }
        })
        // A deployment's Voters profile, if any; a saved column selection
        // still wins (see voterDefaultColumns).
        const omitFields = omittedColumns(
            ["id", "email_verified", "email", "messaging_channel"],
            attributeNames,
            voterColumns
        )
        return {basicInfoFields, attributesFields, omitFields}
    }, [electionEventId, visibleUserAttributes, voterColumns])

    const renderFields = (fields: UserProfileAttribute[]) => {
        const allFields = fields.map((attr) => {
            if (isSecretAttribute(attr)) return null
            if (attr.name === AUTHORIZED_ELECTION_IDS) return null
            if (attr.name === DISABLE_COMMENT) return null
            if (attr.name === VOTED_CHANNEL) return null
            if (attr.annotations?.inputType === "html5-date") {
                return (
                    <FunctionField
                        key={attr.name}
                        source={`attributes['${attr.name}']`}
                        label={getTranslationLabel(attr.name, attr.display_name, t)}
                        render={(record: IUser, source: string | undefined) => {
                            return (
                                <CustomDateField
                                    key={attr.name}
                                    base="attributes"
                                    source={`${attr.name}`}
                                    label={getTranslationLabel(attr.name, attr.display_name, t)}
                                    emptyText="-"
                                />
                            )
                        }}
                    />
                )
            } else if (attr.multivalued) {
                return (
                    <FunctionField
                        key={attr.name}
                        // A source only under a Voters profile, so it can be
                        // hidden by default there; elsewhere it renders as before.
                        source={multivaluedSource(attr.name, voterColumns)}
                        sortable={false}
                        label={getTranslationLabel(attr.name, attr.display_name, t)}
                        render={(record: IUser, source: string | undefined) => {
                            let value: any =
                                attr.name && userBasicInfo.includes(attr.name)
                                    ? (record as any)[attr.name]
                                    : attr?.name
                                      ? (record as any).attributes[attr?.name]
                                      : "-"

                            return (
                                <>
                                    {value ? (
                                        value.map((item: any, index: number) => (
                                            <StyledChip key={index} label={item} />
                                        ))
                                    ) : (
                                        <StyledNull>-</StyledNull>
                                    )}
                                </>
                            )
                        }}
                    />
                )
            }
            return (
                <TextField
                    key={attr.name}
                    source={
                        attr.name && userBasicInfo.includes(attr.name)
                            ? attr.name
                            : `attributes['${attr.name}']`
                    }
                    label={getTranslationLabel(attr.name, attr.display_name, t)}
                    emptyText="-"
                />
            )
        })

        localStorage.removeItem(
            `RaStore.preferences.${getPreferenceKey(
                location.pathname,
                "voters"
            )}.datagrid.availableColumns`
        )

        return allFields
    }

    useEffect(() => {
        if (location.pathname.includes("user-roles")) {
            setUserType("user")
        } else {
            setUserType("voter")
        }
    }, [location.pathname])

    const checkUserEmailAndPhoneNumber = () => {
        if (userRecord) {
            const email = userRecord?.email as string
            const phoneNumber = userRecord?.attributes[PHONE_NUMBER_USER_ATTRIBUTE] as string
            if (email || phoneNumber) {
                return true
            }
        }
        return false
    }

    const checkSupportMaterialsViewed = (record: IUser) => {
        const acknowledgedIds = record?.attributes?.[SUPPORT_MATERIALS_ACKNOWLEDGED] ?? []
        return (
            requiredSupportMaterialDocumentIds.length > 0 &&
            requiredSupportMaterialDocumentIds.every((documentId) =>
                acknowledgedIds.includes(documentId)
            )
        )
    }

    const checkIsVoted = (record: IUser) => {
        return record?.votes_info?.length
            ? !electionId || record.votes_info.some((vote) => vote.election_id === electionId)
            : false
    }

    const CustomListBody = () => {
        // `isLoading` => initial load, `isFetching` => subsequent loads (e.g. paging, filtering)
        const {isLoading, isFetching, perPage, filterValues, page, data} = useListContext()
        // Keep track of the "previous" page/filters in a ref and whether they changed
        const prevStateRef = useRef({perPage, page, filterValues})
        const [filtersChanged, setFiltersChanged] = useState(false)

        // 1. Compare current page and filters with previous
        //    Detect when filters/page change, and set filtersChanged=true
        useEffect(() => {
            const prev = prevStateRef.current
            const changed =
                prev.perPage !== perPage ||
                prev.page !== page ||
                !isEqual(prev.filterValues, filterValues)

            if (changed) {
                setFiltersChanged(true)
            }

            prevStateRef.current = {perPage, page, filterValues}
        }, [perPage, page, filterValues])

        // 2. Detect when the fetch is complete so we can reset filtersChanged if it was set
        useEffect(() => {
            if (!isFetching && filtersChanged) {
                setFiltersChanged(false)
            }
        }, [isFetching, filtersChanged])

        const hasAuthorizedElectionIdsAttributes = useMemo(
            () => visibleUserAttributes?.find((attr) => attr.name === AUTHORIZED_ELECTION_IDS),
            [visibleUserAttributes]
        )

        const showAuthorizedElections = Boolean(
            electionEventId && hasAuthorizedElectionIdsAttributes
        )

        // A voter without authorized elections is authorized for every
        // Election of their Area, so fetch those once for the page's Areas.
        const pageAreaIds = useMemo(() => voterAreaIds((data as IUser[]) ?? []), [data])
        const areaLookup = useQuery<IAreaElections>(GET_AREA_ELECTIONS, {
            variables: {electionEventId, areaIds: pageAreaIds},
            skip: !showAuthorizedElections || pageAreaIds.length === 0,
            // An Area's Contests can change while the portal is open.
            fetchPolicy: "cache-and-network",
        })
        const areaElectionKeys = useMemo(
            () => electionKeysByArea(areaLookup.data),
            [areaLookup.data]
        )

        if (isLoading || (isFetching && filtersChanged)) {
            return <TableSkeleton rowCount={perPage} />
        }

        return (
            <>
                {visibleUserAttributes && votersGridReady && (
                    <ThemeProvider theme={selectionTheme}>
                        <DataGridContainerStyle
                            header={ThreeStateDatagridHeader}
                            preferenceKey={votersGridKey}
                            omit={listFields.omitFields}
                            isOpenSideBar={isOpenSidebar}
                            bulkActionButtons={<BulkActions />}
                            rowClick={false}
                        >
                            <TextField source="id" sx={{display: "block", width: "280px"}} />
                            <BooleanField
                                source="email_verified"
                                label={String(t("usersAndRolesScreen.users.fields.emailVerified"))}
                            />
                            <BooleanField
                                source="enabled"
                                label={String(t("usersAndRolesScreen.users.fields.enabled"))}
                            />
                            {renderFields(listFields.basicInfoFields)}
                            {electionEventId && (
                                <FunctionField
                                    label={String(t("usersAndRolesScreen.users.fields.area"))}
                                    render={(record: IUser) =>
                                        record?.area?.name ? (
                                            <Chip label={areaWithPost(record)} />
                                        ) : (
                                            "-"
                                        )
                                    }
                                />
                            )}
                            {showAuthorizedElections && (
                                <FunctionField
                                    source="attributes.authorized-election-ids"
                                    sortable={false}
                                    label={String(
                                        t(
                                            "usersAndRolesScreen.users.fields.authorized-election-ids"
                                        )
                                    )}
                                    render={(record: IUser) => {
                                        const status = voterElectionsStatus(record, areaLookup)
                                        if (status === "loading") {
                                            return <span>{t("common.label.loadingData")}</span>
                                        }
                                        if (status === "error") {
                                            return <span>{adminTranslate("ra.message.error")}</span>
                                        }
                                        return (
                                            <ReferenceArrayField
                                                record={{
                                                    id: record.id ?? "",
                                                    election_keys: voterElectionKeys(
                                                        record,
                                                        areaElectionKeys
                                                    ),
                                                }}
                                                source="election_keys"
                                                reference="sequent_backend_election_by_external_id"
                                                queryOptions={{
                                                    meta: {
                                                        filter: {
                                                            election_event_id: electionEventId,
                                                        },
                                                    },
                                                }}
                                            >
                                                <SingleFieldList linkType={false}>
                                                    <FunctionField
                                                        render={(e: any) => (
                                                            <Chip
                                                                key={e.id}
                                                                label={aliasRenderer(e)}
                                                            />
                                                        )}
                                                    />
                                                </SingleFieldList>
                                            </ReferenceArrayField>
                                        )
                                    }}
                                />
                            )}

                            {renderFields(listFields.attributesFields)}
                            {electionEventId && isDatafixEvent && (
                                <FunctionField<IUser>
                                    source={`attributes['${VOTED_CHANNEL}']`}
                                    label={String(
                                        t("usersAndRolesScreen.users.fields.voted-channel")
                                    )}
                                    render={(record) => {
                                        const values = record?.attributes?.[VOTED_CHANNEL]
                                        const channel = Array.isArray(values)
                                            ? values[values.length - 1]
                                            : values
                                        return channel && channel !== ATTR_RESET_VALUE
                                            ? channel
                                            : "-"
                                    }}
                                />
                            )}
                            {electionEventId && showVoterListSync && isDatafixEvent && (
                                <FunctionField<IUser>
                                    source={`attributes['${DISABLE_COMMENT}']`}
                                    label={String(
                                        t("usersAndRolesScreen.users.fields.disable-comment")
                                    )}
                                    render={(record) => {
                                        const values = record?.attributes?.[DISABLE_COMMENT]
                                        const comment = Array.isArray(values)
                                            ? values[values.length - 1]
                                            : values
                                        return comment && comment !== ATTR_RESET_VALUE
                                            ? comment
                                            : "-"
                                    }}
                                />
                            )}
                            {electionEventId && (
                                <FunctionField<IUser>
                                    source="has_voted"
                                    label={String(t("usersAndRolesScreen.users.fields.has_voted"))}
                                    render={(record, source) => {
                                        let newRecord = {
                                            has_voted: checkIsVoted(record),
                                            ...record,
                                        }
                                        return source ? (
                                            <BooleanField
                                                record={newRecord}
                                                source={source as keyof IUser}
                                            />
                                        ) : null
                                    }}
                                />
                            )}
                            {electionEventId && isSupportMaterialsMandatory && (
                                <FunctionField<IUser>
                                    source={`attributes['${SUPPORT_MATERIALS_ACKNOWLEDGED}']`}
                                    label={String(
                                        t(
                                            "usersAndRolesScreen.users.fields.support_materials_viewed"
                                        )
                                    )}
                                    render={(record, source) => {
                                        let newRecord = {
                                            support_materials_viewed:
                                                checkSupportMaterialsViewed(record),
                                            ...record,
                                        }
                                        return source ? (
                                            <BooleanField
                                                record={newRecord}
                                                source="support_materials_viewed"
                                            />
                                        ) : null
                                    }}
                                />
                            )}
                            {!canEditVoters &&
                            !canEditVotersEmailTlf &&
                            !canDeleteVoters &&
                            !canSendTemplates &&
                            !canManuallyVerify &&
                            !canGenerateVoterInformationLetter &&
                            !canChangePassword &&
                            !showVotersLogs ? null : (
                                <WrapperField source="actions" label="Actions">
                                    <ListActionsMenu actions={actions} />
                                </WrapperField>
                            )}
                            {electionEventId && (
                                <FunctionField<IUser>
                                    source="messaging_channel"
                                    label={String(t("messaging.voter.listChannel"))}
                                    sortable={false}
                                    render={(record) => {
                                        const channel = voterChannel(
                                            record.email,
                                            record.attributes
                                        )
                                        return channel ? (
                                            <ChannelLabel
                                                channel={channel.channel}
                                                label={t(`messaging.channel.${channel.channel}`)}
                                            />
                                        ) : (
                                            "-"
                                        )
                                    }}
                                />
                            )}
                        </DataGridContainerStyle>
                    </ThemeProvider>
                )}
                {/* Custom filters menu */}
                {showVotersFilters && (
                    <Menu
                        id="custom-filters-menu"
                        anchorEl={anchorEl}
                        open={openCustomMenu}
                        onClose={handleCloseCustomMenu}
                        MenuListProps={{
                            "aria-labelledby": "basic-button",
                        }}
                    >
                        {/* {customFiltersList} */}
                        {renderMenuItems()}
                    </Menu>
                )}
                {/* Custom filters menu */}
            </>
        )
    }

    return (
        <>
            {
                <List
                    resource="user"
                    storeKey={`${getPreferenceKey(location.pathname, "voters")}`}
                    queryOptions={{
                        refetchInterval: globalSettings.QUERY_POLL_INTERVAL_MS,
                    }}
                    empty={hasCustomFilter ? false : <Empty />}
                    actions={
                        <SelectionAwareListActions
                            withColumns={showVotersColumns && votersGridReady}
                            preferenceKey={votersGridKey}
                            withFilter={showVotersFilters}
                            withImport={
                                userType
                                    ? userType === "voter"
                                        ? canImportVoters
                                        : canImportUsers
                                    : false
                            }
                            doImport={handleImport}
                            withExport={canExportVoters}
                            doExport={handleExport}
                            isExportDisabled={openExport}
                            open={openDrawer}
                            setOpen={setOpenDrawer}
                            Component={
                                <CreateUser
                                    electionEventId={electionEventId}
                                    close={handleClose}
                                    rolesList={rolesList || []}
                                    userAttributes={visibleUserAttributes || []}
                                    userAttributeGroups={userAttributeGroups}
                                />
                            }
                            withComponent={canCreateVoters}
                            extraActions={[
                                ...listActions,
                                ...(electionEventId && showVoterListSync
                                    ? [
                                          <Button
                                              key="datafix-reconciliation-sync"
                                              onClick={() => setOpenReconciliationWizard(true)}
                                          >
                                              <SyncAltIcon sx={{mr: 1}} />
                                              {t("reconciliation.menuButton")}
                                          </Button>,
                                      ]
                                    : []),
                            ]}
                        />
                    }
                    filter={{
                        ...myFilters,
                        ...permanentFilters,
                    }}
                    aside={aside}
                    filters={Filters}
                    filterDefaultValues={authorizedElectionAlias ? {enabled: true} : undefined}
                    disableSyncWithLocation
                >
                    <LinkedVoterFilter username={linkedVoter} onHandled={onLinkedVoterHandled} />
                    <CustomListBody />
                </List>
            }

            <ResourceListStyles.Drawer anchor="right" open={open} onClose={handleClose}>
                <EditUser
                    id={recordIds[0] as string}
                    electionEventId={electionEventId}
                    electionId={electionId}
                    close={handleClose}
                    rolesList={rolesList || []}
                    userAttributes={visibleUserAttributes || []}
                    userAttributeGroups={userAttributeGroups}
                    record={userRecord}
                    onTaskLaunched={handleEditUserTask}
                />
            </ResourceListStyles.Drawer>
            <ResourceListStyles.Drawer anchor="right" open={openSendTemplate} onClose={handleClose}>
                <SendTemplate
                    ids={recordIds}
                    audienceSelection={audienceSelection}
                    electionEventId={electionEventId}
                    close={handleClose}
                    secretAttributeNames={secretAttributeNames}
                />
            </ResourceListStyles.Drawer>
            <ResourceListStyles.Drawer anchor="right" open={openNew} onClose={handleClose}>
                <CreateUser
                    electionEventId={electionEventId}
                    close={handleClose}
                    rolesList={rolesList || []}
                    userAttributes={visibleUserAttributes || []}
                    userAttributeGroups={userAttributeGroups}
                />
            </ResourceListStyles.Drawer>
            <Dialog
                variant="warning"
                open={openDeleteModal}
                ok={String(t("common.label.delete"))}
                cancel={String(t("common.label.cancel"))}
                title={String(t("common.label.warning"))}
                handleClose={(result: boolean) => {
                    if (result) {
                        confirmDeleteAction()
                    }
                    setOpenDeleteModal(false)
                }}
            >
                {t(`usersAndRolesScreen.${electionEventId ? "voters" : "users"}.delete.body`)}
            </Dialog>

            {openManualVerificationModal && tenantId && electionEventId && recordIds[0] && (
                <ManualVerificationDialog
                    key={JSON.stringify([
                        authContext.userId,
                        tenantId,
                        electionEventId,
                        recordIds[0],
                    ])}
                    tenantId={tenantId}
                    electionEventId={electionEventId}
                    voterId={String(recordIds[0])}
                    reachable={checkUserEmailAndPhoneNumber()}
                    onClose={() => {
                        setOpenManualVerificationModal(false)
                        setRecordIds([])
                    }}
                />
            )}

            {electionEventId && showVoterListSync ? (
                <ReconciliationWizard
                    open={openReconciliationWizard}
                    electionEventId={electionEventId}
                    onClose={() => setOpenReconciliationWizard(false)}
                />
            ) : null}

            <ImportDataDrawer
                open={openImportDrawer}
                closeDrawer={() => setOpenImportDrawer(false)}
                title="electionEventScreen.import.title"
                subtitle="electionEventScreen.import.subtitle"
                paragraph="electionEventScreen.import.votersParagraph"
                fileIntegrityPolicy={
                    (electionEventRecord?.presentation as IElectionEventPresentation | undefined)
                        ?.file_integrity_policy
                }
                disableImport={Boolean(electionEventId && !electionEventRecord)}
                doImport={handleImportVoters}
                errors={null}
            />
            <Dialog
                variant="warning"
                open={openDeleteBulkModal}
                ok={String(
                    t(
                        `usersAndRolesScreen.${
                            electionEventId ? "voters" : "users"
                        }.delete.okSelected`,
                        {count: deleteScope.selectedCount}
                    )
                )}
                cancel={String(t("common.label.cancel"))}
                title={String(t("common.label.warning"))}
                middleActions={
                    electionEventId && deleteScope.matchingCount > deleteScope.selectedCount
                        ? [
                              <Button
                                  key="delete-all-matching"
                                  variant="warning"
                                  disabled={deletingBulk}
                                  onClick={() => {
                                      if (deletingBulk) {
                                          return
                                      }
                                      confirmDeleteBulkAction(true)
                                      setOpenDeleteBulkModal(false)
                                      unselectAll()
                                  }}
                              >
                                  {t(
                                      `usersAndRolesScreen.${
                                          electionEventId ? "voters" : "users"
                                      }.delete.okAllMatching`
                                  )}
                              </Button>,
                          ]
                        : []
                }
                handleClose={(result: boolean) => {
                    if (result) {
                        confirmDeleteBulkAction(false)
                    }
                    setOpenDeleteBulkModal(false)
                    unselectAll()
                }}
            >
                {t(
                    `usersAndRolesScreen.${electionEventId ? "voters" : "users"}.delete.${
                        electionEventId && deleteScope.matchingCount > deleteScope.selectedCount
                            ? "bulkBodyChoose"
                            : "bulkBodySelected"
                    }`,
                    {count: deleteScope.selectedCount}
                )}
            </Dialog>

            <Dialog
                variant="info"
                open={openExport}
                ok={String(t("common.label.export"))}
                okEnabled={() => !exporting}
                cancel={String(t("common.label.cancel"))}
                title={String(t("common.label.export"))}
                handleClose={(result: boolean) => {
                    if (result) {
                        confirmExportAction()
                    } else {
                        setExportDocumentId(undefined)
                        setExporting(false)
                        setOpenExport(false)
                    }
                }}
            >
                {t("common.export")}
                {electionEventId &&
                    canReadVoterSecretAttributes &&
                    secretAttributeNames.length > 0 && (
                        <Box sx={{mt: 2}}>
                            <FormControlLabel
                                control={
                                    <Checkbox
                                        checked={includeSecretAttributes}
                                        onChange={(event) =>
                                            setIncludeSecretAttributes(event.target.checked)
                                        }
                                    />
                                }
                                label={String(
                                    t("usersAndRolesScreen.voters.secretAttribute.includeInExport")
                                )}
                            />
                            {includeSecretAttributes && (
                                <Typography color="warning.main" variant="body2">
                                    {t("usersAndRolesScreen.voters.secretAttribute.exportWarning")}
                                </Typography>
                            )}
                        </Box>
                    )}
                {exporting ? (
                    <FormStyles.ReservedProgressSpace>
                        <FormStyles.ShowProgress />
                        {exportDocumentId ? (
                            <DownloadDocument
                                documentId={exportDocumentId}
                                electionEventId={electionEventId ?? ""}
                                fileName={`users-export.csv`}
                                onDownload={() => {
                                    console.log("onDownload called")
                                    setExportDocumentId(undefined)
                                    setExporting(false)
                                    setOpenExport(false)
                                }}
                            />
                        ) : null}
                    </FormStyles.ReservedProgressSpace>
                ) : null}
            </Dialog>

            <Dialog
                fullWidth={true}
                variant="info"
                maxWidth={"xl"}
                title={String(t("usersAndRolesScreen.voters.logs.label"))}
                ok={String(t("common.label.close"))}
                open={openUsersLogsModal}
                handleClose={handleClose}
            >
                <>
                    {/* The conditional below prevents re-rendering and data
                refetching when closing the dialog with no id */}
                    {privacyPresentation?.ballot_identity === EBallotIdentity.PSEUDONYM && (
                        <Typography variant="body2" sx={{mb: 2}}>
                            {t("ballotPrivacy.userLogs")}
                        </Typography>
                    )}
                    {recordIds && recordIds.length > 0 && (
                        <ElectoralLogList
                            electionEventId={electionEventId}
                            showActions={false}
                            filterToShow={ElectoralLogFilters.USER_ID}
                            filterValue={recordIds[0]?.toString()}
                        />
                    )}
                </>
            </Dialog>

            <Dialog
                variant="info"
                open={openVoterInformationLetter}
                ok={String(t("usersAndRolesScreen.voters.voterInformationLetter.generate"))}
                okEnabled={() => !generatingVoterInformationLetter}
                cancel={String(t("common.label.cancel"))}
                title={String(t("usersAndRolesScreen.voters.voterInformationLetter.label"))}
                handleClose={(result: boolean) => {
                    if (result) {
                        void confirmVoterInformationLetter()
                        return
                    }
                    setOpenVoterInformationLetter(false)
                    setRecordIds([])
                }}
            >
                <Typography>
                    {t("usersAndRolesScreen.voters.voterInformationLetter.confirmation")}
                </Typography>
                <FormStyles.ReservedProgressSpace>
                    {generatingVoterInformationLetter ? <FormStyles.ShowProgress /> : null}
                </FormStyles.ReservedProgressSpace>
            </Dialog>

            <Dialog
                fullWidth={true}
                variant="info"
                maxWidth={"sm"}
                title={String(t("tasksScreen.documentAccess.title"))}
                ok={String(t("common.label.close"))}
                open={Boolean(voterInformationLetterPassword)}
                handleClose={() => setVoterInformationLetterPassword(undefined)}
            >
                {voterInformationLetterPassword ? (
                    <VoterInformationLetterPasswordAccess
                        pdfPassword={voterInformationLetterPassword}
                    />
                ) : null}
            </Dialog>

            {openEditPassword && (
                <EditPassword
                    open={openEditPassword}
                    handleClose={() => setOpenEditPassword(false)}
                    id={recordIds[0] as string}
                    electionEventId={electionEventId}
                />
            )}
        </>
    )
}

interface TableSkeletonProps {
    rowCount?: number
    columnWidths?: string[]
}

export const TableSkeleton: React.FC<TableSkeletonProps> = ({
    rowCount = 10,
    columnWidths = ["10%", "20%", "20%", "10%", "15%", "25%"],
}) => {
    return (
        <Box sx={{width: "100%", p: 2}}>
            {Array.from({length: rowCount}).map((_, rowIndex) => (
                <Box key={rowIndex} sx={{display: "flex", gap: 2, mb: 1, alignItems: "center"}}>
                    {columnWidths.map((width, colIndex) => (
                        <Skeleton
                            key={`${rowIndex}-${colIndex}`}
                            variant="text"
                            sx={{width, height: 24}}
                        />
                    ))}
                </Box>
            ))}
        </Box>
    )
}
