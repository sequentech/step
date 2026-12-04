// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useMemo, useState} from "react"
import {
    CircularProgress,
    Typography,
    InputLabel,
    Select,
    MenuItem,
    FormControl,
    OutlinedInput,
    IconButton,
    Autocomplete,
    TextField,
    Box,
    Button,
} from "@mui/material"
import InputAdornment from "@mui/material/InputAdornment"
import {
    CreateKeysCeremonyMutation,
    Sequent_Backend_Election,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Keys_Ceremony,
    Sequent_Backend_Trustee,
} from "@/gql/graphql"
import {
    useGetList,
    useRefresh,
    SimpleForm,
    TextInput,
    CheckboxGroupInput,
    useGetOne,
    useNotify,
    useTranslate,
    ValidationErrorMessage,
    AutocompleteInput,
    ReferenceInput,
    BooleanInput,
    required,
} from "react-admin"
import ArrowForwardIosIcon from "@mui/icons-material/ArrowForwardIos"
import ArrowBackIosIcon from "@mui/icons-material/ArrowBackIos"
import {FieldValues, SubmitHandler, useWatch} from "react-hook-form"
import {useMutation} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {CREATE_KEYS_CEREMONY} from "@/queries/CreateKeysCeremony"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {Dialog} from "@sequentech/ui-essentials"
import {
    EElectionEventCeremoniesPolicy,
    IElectionEventPresentation,
    isNull,
} from "@sequentech/ui-core"
import {WizardStyles} from "@/components/styles/WizardStyles"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {IPermissions} from "@/types/keycloak"
import {Clear} from "@mui/icons-material"
import {CreateKeysError} from "@/types/ceremonies"
import {
    type ElectionSearchQuery,
    electionSearchFilter,
    electionSearchText,
} from "@/services/ElectionSearch"
import {AuthContext} from "@/providers/AuthContextProvider"
import {canChooseAllElections, defaultTrusteeNames, needsMoreTrustees} from "./configureStepRules"

const ITEM_HEIGHT = 48
const ITEM_PADDING_TOP = 8
const MenuProps = {
    PaperProps: {
        style: {
            maxHeight: ITEM_HEIGHT * 4 + ITEM_PADDING_TOP,
        },
    },
}
const TRUSTEE_CHECKBOXES_SX = {
    [`.MuiFormGroup-root`]: {
        width: "100%",
        height: "200px",
        display: "flex",
        flexDirection: "column",
        flexFlow: "column",
        overflowY: "scroll",
    },
}

const SELECTION_KEY = "keysGeneration.configureStep.trusteeSelection"

/**
 * The record of this form, which creates a new ceremony and so has none.
 * react-admin's form otherwise takes the ambient record (the election event
 * being edited) as its own, merges it into the defaults and resets the form
 * whenever that record is refreshed, undoing the user's choices. It is one
 * stable object, so no re-render ever looks like a new record. A different
 * tenant or event still mounts a fresh form (see `ConfigureStep`'s key).
 */
const CREATE_FORM_RECORD = {}

/**
 * Elections are only searched once at least this many characters are typed.
 * The autocomplete's filter values are what `electionSearchFilter` returns,
 * `{_or: {format, value, text}}`, so the typed text is read from `_or`.
 */
const MIN_ELECTION_SEARCH_LENGTH = 3
const enableElectionSearch = (filterValues?: {_or?: ElectionSearchQuery | null}): boolean =>
    electionSearchText(filterValues?._or).length >= MIN_ELECTION_SEARCH_LENGTH

/**
 * How many trustees are selected, and what to do when they are too few. It is
 * rendered outside `.keys-ceremony-trustees`, so it stays visible when a
 * tenant's custom CSS hides the trustees picker.
 */
const TrusteeSelectionSummary: React.FC<{total: number}> = ({total}) => {
    const {t, i18n} = useTranslation()
    const [selected, threshold] = useWatch({name: ["trusteeNames", "threshold"]})
    const count = Array.isArray(selected) ? selected.length : 0
    return (
        <Box
            className="keys-ceremony-trustee-summary"
            role="status"
            aria-live="polite"
            dir={i18n.dir(i18n.language)}
        >
            <Typography variant="body2">
                {t(`${SELECTION_KEY}.selectedCount`, {selected: count, total})}
            </Typography>
            {needsMoreTrustees(selected, threshold) ? (
                <WizardStyles.ErrorMessage variant="body2">
                    {t(`${SELECTION_KEY}.needMore`, {threshold: Number(threshold)})}
                </WizardStyles.ErrorMessage>
            ) : null}
        </Box>
    )
}

/** Why the trustees cannot be listed, with a retry. */
const TrusteesLoadError: React.FC<{error: unknown; retry: () => void}> = ({error, retry}) => {
    const {t, i18n} = useTranslation()
    return (
        <Box className="keys-ceremony-trustees-error" dir={i18n.dir(i18n.language)}>
            <WizardStyles.ErrorMessage variant="body2" role="alert">
                {t(`${SELECTION_KEY}.loadError`, {
                    error: error instanceof Error ? error.message : String(error),
                })}
            </WizardStyles.ErrorMessage>
            <Button variant="outlined" onClick={retry}>
                {t(`${SELECTION_KEY}.retry`)}
            </Button>
        </Box>
    )
}

export interface ConfigureStepProps {
    currentCeremony: Sequent_Backend_Keys_Ceremony | null
    setCurrentCeremony: (keysCeremony: Sequent_Backend_Keys_Ceremony) => void
    electionEvent: Sequent_Backend_Election_Event
    openCeremonyStep: () => void
    goBack: () => void
}

/**
 * A different tenant or election event mounts a new form: neither the trustees
 * listed nor the choices made for the previous one are reused.
 */
export const ConfigureStep: React.FC<ConfigureStepProps> = (props) => {
    const [tenantId] = useTenantStore()
    const {electionEvent} = props
    return (
        <ConfigureStepForEvent
            key={`${tenantId}/${electionEvent.tenant_id}/${electionEvent.id}`}
            {...props}
        />
    )
}

const ConfigureStepForEvent: React.FC<ConfigureStepProps> = ({
    currentCeremony,
    setCurrentCeremony,
    electionEvent,
    openCeremonyStep,
    goBack,
}) => {
    const {t, i18n} = useTranslation()
    const [tenantId] = useTenantStore()
    const notify = useNotify()
    const translate = useTranslate()
    const authContext = useContext(AuthContext)
    const allElectionsAllowed = canChooseAllElections(authContext.permissionLabels)
    const [newId, setNewId] = useState<string | null>(null)
    const [isLoading, setIsLoading] = useState(false)
    const [openConfirmationModal, setOpenConfirmationModal] = useState(false)
    const [createKeysCeremonyMutation] = useMutation<CreateKeysCeremonyMutation>(
        CREATE_KEYS_CEREMONY,
        {
            context: {
                headers: {
                    "x-hasura-role": IPermissions.ADMIN_CEREMONY,
                },
            },
        }
    )
    const [errors, setErrors] = useState<String | null>(null)
    const [threshold, setThreshold] = useState<number>(2)
    const [isAutomaticCeremony, setIsAutomaticCeremony] = useState<boolean>(false)
    const [electionId, setElectionId] = useState<string | null>(null)
    const [trusteeNames, setTrusteeNames] = useState<string[]>([])
    const refresh = useRefresh()
    const aliasRenderer = useAliasRenderer()
    const {
        data: trusteeList,
        error: trusteesError,
        refetch: refetchTrustees,
        isPlaceholderData: isTrusteesPlaceholder,
    } = useGetList<Sequent_Backend_Trustee>(
        "sequent_backend_trustee",
        {
            pagination: {page: 1, perPage: 200},
            sort: {field: "last_updated_at", order: "DESC"},
            filter: {
                tenant_id: electionEvent.tenant_id,
            },
        }
    )
    const {data: electionById} = useGetOne<Sequent_Backend_Election>(
        "sequent_backend_election",
        {
            id: electionId,
            meta: {
                tenant_id: tenantId,
                election_event_id: electionEvent.id,
                keys_ceremony_id: {
                    format: "hasura-raw-query",
                    value: {_is_null: true},
                },
            },
        },
        {enabled: !!electionId}
    )
    const {data: keysCeremony, isLoading: isOneLoading} = useGetOne<Sequent_Backend_Keys_Ceremony>(
        "sequent_backend_keys_ceremony",
        {
            id: newId,
            meta: {
                tenant_id: tenantId,
                election_event_id: electionEvent.id,
            },
        }
    )

    const [filterTrustees, setFilterTrustees] = useState<string>("")
    const [filteredTrustees, setFilteredTrustees] = useState<
        Sequent_Backend_Trustee[] | undefined
    >()

    const filteredTrusteesSorted = useMemo(
        () =>
            [...(filteredTrustees ?? [])]?.sort((a, b) =>
                (a.name ?? "").localeCompare(b.name ?? "")
            ),
        [filteredTrustees]
    )
    const trusteeListSorted = useMemo(
        () => [...(trusteeList ?? [])]?.sort((a, b) => (a.name ?? "").localeCompare(b.name ?? "")),
        [trusteeList]
    )
    const allTrusteeNames = useMemo(() => defaultTrusteeNames(trusteeList), [trusteeList])

    // The first successful read of the trustees becomes the form's default
    // selection: every trustee. It is taken once, so a refetch or a re-render
    // never resets the selection the user made, nor refills a cleared one.
    const [initialTrusteeNames, setInitialTrusteeNames] = useState<string[] | null>(null)
    if (
        initialTrusteeNames === null &&
        !trusteesError &&
        !isTrusteesPlaceholder &&
        allTrusteeNames.length > 0
    ) {
        setInitialTrusteeNames(allTrusteeNames)
    }
    const defaultValues = useMemo(
        () =>
            initialTrusteeNames && {
                threshold: 2,
                electionId: null,
                trusteeNames: initialTrusteeNames,
            },
        [initialTrusteeNames]
    )

    useEffect(() => {
        setFilteredTrustees(
            trusteeList?.filter((trustee: Sequent_Backend_Trustee) =>
                trustee?.name?.toLowerCase().includes(filterTrustees)
            ) ?? []
        )
    }, [filterTrustees, trusteeList])

    useEffect(() => {
        if (isNull(newId)) {
            return
        }
        if (isLoading && trusteesError && !isOneLoading) {
            setIsLoading(false)
            notify(
                t("keysGeneration.configureStep.errorCreatingCeremony", {
                    error: trusteesError + "",
                }),
                {
                    type: "error",
                }
            )
            refresh()
            return
        }
        if (isLoading && !trusteesError && !isOneLoading && !currentCeremony && keysCeremony) {
            setIsLoading(false)
            setCurrentCeremony(keysCeremony)
            openCeremonyStep()
            notify(t("keysGeneration.configureStep.createCeremonySuccess"), {type: "success"})
            refresh()
            return
        }
    }, [isLoading, keysCeremony, isOneLoading, trusteesError])

    // Until the trustees are first listed there is no selection to offer:
    // say why, and how to go on.
    if (!defaultValues) {
        return (
            <WizardStyles.ContentBox>
                <WizardStyles.MainContent>
                    <WizardStyles.StepHeader variant="h4" dir={i18n.dir(i18n.language)}>
                        {t("keysGeneration.configureStep.title")}
                    </WizardStyles.StepHeader>
                    {trusteesError ? (
                        <TrusteesLoadError error={trusteesError} retry={() => refetchTrustees()} />
                    ) : trusteeList && !isTrusteesPlaceholder ? (
                        <Box className="keys-ceremony-trustees-empty" role="alert">
                            <Typography variant="body2" dir={i18n.dir(i18n.language)}>
                                {t(`${SELECTION_KEY}.empty`)}
                            </Typography>
                            <Button variant="outlined" onClick={() => refetchTrustees()}>
                                {t(`${SELECTION_KEY}.retry`)}
                            </Button>
                        </Box>
                    ) : (
                        <Box
                            className="keys-ceremony-trustees-loading"
                            role="status"
                            sx={{display: "flex", alignItems: "center", gap: 1}}
                        >
                            <CircularProgress size={20} aria-hidden />
                            <Typography variant="body2" dir={i18n.dir(i18n.language)}>
                                {t(`${SELECTION_KEY}.loading`)}
                            </Typography>
                        </Box>
                    )}
                </WizardStyles.MainContent>
                <Box sx={{display: "flex", padding: 2}}>
                    <WizardStyles.BackButton
                        color="info"
                        onClick={goBack}
                        className="keys-back-button"
                    >
                        <ArrowBackIosIcon />
                        {t("common.label.back")}
                    </WizardStyles.BackButton>
                </Box>
            </WizardStyles.ContentBox>
        )
    }

    // called by confirmCreateKeysCeremony() to create the Keys Ceremony
    const createKeysCeremony: (input: {
        threshold: number
        trusteeNames: string[]
        electionId?: string
        name?: string
        isAutomaticCeremony: boolean
    }) => Promise<string | null> = async ({
        threshold,
        trusteeNames,
        electionId,
        name,
        isAutomaticCeremony,
    }) => {
        const {data, errors} = await createKeysCeremonyMutation({
            variables: {
                electionEventId: electionEvent.id,
                threshold,
                trusteeNames,
                electionId: electionId || null,
                name: name ?? t("keysGeneration.configureStep.name"),
                isAutomaticCeremony: isAutomaticCeremony ?? false,
            },
        })

        let error_message = data?.create_keys_ceremony?.error_message
        if (error_message) {
            let error = error_message as CreateKeysError
            if (error == CreateKeysError.PERMISSION_LABELS) {
                setErrors(t("keysGeneration.configureStep.errorPermisionLabels"))
            } else if (error == CreateKeysError.ALL_ELECTIONS_WITH_PERMISSION_LABELS) {
                setErrors(t("keysGeneration.configureStep.errorAllElectionsPermissionLabels"))
            }
        }
        if (errors) {
            setErrors(t("keysGeneration.configureStep.errorCreatingCeremony", {code: error + ""}))
            return null
        }
        if (data) {
            console.log(data)
        }
        return data?.create_keys_ceremony?.keys_ceremony_id ?? null
    }

    // Called by the confirmation dialog to create the Keys Ceremony
    const confirmCreateKeysCeremony = async () => {
        if (isLoading) {
            return
        }
        setErrors(null)
        setIsLoading(true)
        let electionName = electionId
            ? electionById
                ? aliasRenderer(electionById)
                : t("keysGeneration.configureStep.allElections")
            : t("keysGeneration.configureStep.allElections")

        try {
            const keysCeremonyId = await createKeysCeremony({
                threshold,
                trusteeNames,
                name: electionName,
                electionId: electionId ?? undefined,
                isAutomaticCeremony: isAutomaticCeremony,
            })
            if (keysCeremonyId) {
                setNewId(keysCeremonyId)
            } else {
                notify(t("keysGeneration.configureStep.errorCreatingCeremony", {error: "error"}), {
                    type: "error",
                })
                setIsLoading(false)
            }
        } catch (error) {
            setErrors(t("keysGeneration.configureStep.errorCreatingCeremony", {error: error + ""}))
            setIsLoading(false)
        }
    }

    // Called by the form. Saves the information and shows the confirmation
    // dialog
    const onSubmit: SubmitHandler<FieldValues> = async ({
        threshold,
        trusteeNames,
        electionId,
        isAutomatic,
    }) => {
        if (isLoading) {
            return
        }
        if (!electionId && !allElectionsAllowed) {
            setErrors(t("keysGeneration.configureStep.errorAllElectionsPermissionLabels"))
            return
        }
        setErrors(null)
        setThreshold(Number(threshold))
        setTrusteeNames(trusteeNames)
        setOpenConfirmationModal(true)
        setElectionId(electionId ?? null)
        setIsAutomaticCeremony(isAutomatic)
    }

    // validates threshold is within the limits
    const thresholdValidator = (value: string): ValidationErrorMessage | null => {
        const thresholdInput = Number(value)
        const max = trusteeList?.length ?? 0

        if (thresholdInput < 2 || thresholdInput > max) {
            return t("keysGeneration.configureStep.errorThreshold", {
                selected: thresholdInput,
                min: 2,
                max: max,
            })
        }

        return null
    }

    // validates selected trustees
    const trusteeListValidator = (
        value: string[],
        values: FieldValues
    ): ValidationErrorMessage | null => {
        const length = value && value ? value.length : 0
        const requiredTrustees = Number(values.threshold)
        if (length < requiredTrustees) {
            return t("keysGeneration.configureStep.errorMinTrustees", {
                selected: length,
                threshold: requiredTrustees,
                count: length,
            })
        } else {
            return null
        }
    }

    const validateTrusteeList = [trusteeListValidator]
    const validateThreshold = [thresholdValidator]

    const isElectionEventAutomatedCeremonyPolicy =
        electionEvent.presentation?.ceremonies_policy ===
        EElectionEventCeremoniesPolicy.AUTOMATED_CEREMONIES

    return (
        <>
            <WizardStyles.ContentBox>
                <SimpleForm
                    record={CREATE_FORM_RECORD}
                    defaultValues={defaultValues}
                    onSubmit={onSubmit}
                    toolbar={
                        <WizardStyles.Toolbar>
                            <WizardStyles.BackButton
                                color="info"
                                onClick={goBack}
                                className="keys-back-button"
                            >
                                <ArrowBackIosIcon />
                                {t("common.label.back")}
                            </WizardStyles.BackButton>
                            <WizardStyles.CreateButton
                                className="keys-create-button"
                                icon={<ArrowForwardIosIcon />}
                                label={String(t("keysGeneration.configureStep.create"))}
                            />
                        </WizardStyles.Toolbar>
                    }
                >
                    <WizardStyles.MainContent>
                        <WizardStyles.StepHeader variant="h4" dir={i18n.dir(i18n.language)}>
                            {t("keysGeneration.configureStep.title")}
                        </WizardStyles.StepHeader>
                        <Typography variant="body2" dir={i18n.dir(i18n.language)}>
                            {t("keysGeneration.configureStep.subtitle")}
                        </Typography>

                        <TextInput
                            dir={i18n.dir(i18n.language)}
                            source="threshold"
                            sx={{"& .MuiInputLabel-root.Mui-error": {color: "error.dark"}}}
                            label={String(t("keysGeneration.configureStep.threshold"))}
                            value={threshold}
                            validate={validateThreshold}
                            type="number"
                            InputLabelProps={{
                                shrink: true,
                            }}
                            variant="filled"
                        />
                        {isElectionEventAutomatedCeremonyPolicy && (
                            <BooleanInput
                                disabled={!isElectionEventAutomatedCeremonyPolicy}
                                source="isAutomatic"
                                label={String(
                                    t("keysGeneration.configureStep.automaticCeremonyToggle")
                                )}
                            />
                        )}
                        {trusteesError ? (
                            <TrusteesLoadError
                                error={trusteesError}
                                retry={() => refetchTrustees()}
                            />
                        ) : null}
                        {trusteeList ? (
                            <Box
                                className="keys-ceremony-trustees"
                                sx={{display: "flex", flexDirection: "column"}}
                            >
                                <InputLabel dir={i18n.dir(i18n.language)}>
                                    {t("keysGeneration.configureStep.trusteeList")}
                                </InputLabel>
                                <FormControl>
                                    <InputLabel htmlFor="trustees-filter">
                                        {t("keysGeneration.configureStep.filterTrustees")}
                                    </InputLabel>
                                    <OutlinedInput
                                        id="trustees-filter"
                                        dir={i18n.dir(i18n.language)}
                                        label={String(
                                            t("keysGeneration.configureStep.filterTrustees")
                                        )}
                                        value={filterTrustees}
                                        type="text"
                                        onChange={(e) => setFilterTrustees(e.target.value)}
                                        endAdornment={
                                            <InputAdornment position="end">
                                                <IconButton
                                                    onClick={() => setFilterTrustees("")}
                                                    aria-label={translate(
                                                        "ra.action.clear_input_value"
                                                    )}
                                                    edge="end"
                                                >
                                                    <Clear />
                                                </IconButton>
                                            </InputAdornment>
                                        }
                                    />
                                </FormControl>
                                <CheckboxGroupInput
                                    sx={TRUSTEE_CHECKBOXES_SX}
                                    dir={i18n.dir(i18n.language)}
                                    validate={validateTrusteeList}
                                    label=""
                                    source="trusteeNames"
                                    choices={filteredTrusteesSorted || trusteeListSorted}
                                    translateChoice={false}
                                    optionText="name"
                                    optionValue="name"
                                    row={false}
                                    className="keys-trustees-input"
                                />
                            </Box>
                        ) : null}
                        <TrusteeSelectionSummary total={allTrusteeNames.length} />
                        <InputLabel dir={i18n.dir(i18n.language)}>
                            {t("electionScreen.common.title")}
                        </InputLabel>

                        <ReferenceInput
                            fullWidth
                            label={String(t("electionScreen.common.title"))}
                            source="electionId"
                            id="searchable-elections"
                            reference="sequent_backend_election"
                            enableGetChoices={enableElectionSearch}
                            filter={{
                                tenant_id: electionEvent.tenant_id,
                                election_event_id: electionEvent.id,
                                keys_ceremony_id: {
                                    format: "hasura-raw-query",
                                    value: {_is_null: true},
                                },
                            }}
                            perPage={50}
                            sort={{field: "external_id", order: "ASC"}}
                        >
                            <AutocompleteInput
                                className="election-selector"
                                optionText={aliasRenderer}
                                filterToQuery={electionSearchFilter}
                                debounce={100}
                                emptyText={
                                    allElectionsAllowed
                                        ? t("keysGeneration.configureStep.allElections")
                                        : undefined
                                }
                                validate={allElectionsAllowed ? undefined : required()}
                            />
                        </ReferenceInput>

                        {errors ? (
                            <WizardStyles.ErrorMessage variant="body2" className="keys-error">
                                {errors}
                            </WizardStyles.ErrorMessage>
                        ) : null}
                        {isLoading ? <CircularProgress /> : null}
                    </WizardStyles.MainContent>
                </SimpleForm>
                <Dialog
                    variant="warning"
                    open={openConfirmationModal}
                    ok={String(t("keysGeneration.configureStep.confirmdDialog.ok"))}
                    cancel={String(t("keysGeneration.configureStep.confirmdDialog.cancel"))}
                    title={
                        isAutomaticCeremony
                            ? t(
                                  "keysGeneration.configureStep.confirmdDialog.automaticCeremonyTitle"
                              )
                            : t("keysGeneration.configureStep.confirmdDialog.title")
                    }
                    handleClose={(result: boolean) => {
                        if (result) {
                            confirmCreateKeysCeremony()
                        }
                        setOpenConfirmationModal(false)
                    }}
                >
                    {isAutomaticCeremony
                        ? t(
                              "keysGeneration.configureStep.confirmdDialog.automaticCeremonyDescription"
                          )
                        : t("keysGeneration.configureStep.confirmdDialog.description")}
                </Dialog>
            </WizardStyles.ContentBox>
        </>
    )
}
